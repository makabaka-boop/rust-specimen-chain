//! Sample handlers: registration, transactional bulk import, status updates,
//! location moves, and read queries.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::error::{AppError, AppResult};
use crate::models::{
    BulkImportRequest, MoveLocationRequest, RegisterSampleRequest, Sample, StatusLog,
    UpdateStatusRequest,
};
use crate::occupancy;
use crate::routes::helpers::{now, write_audit};
use crate::state_machine;
use crate::AppState;

/// `POST /api/v1/samples` — register a single sample.
pub async fn register_sample(
    State(state): State<AppState>,
    Json(req): Json<RegisterSampleRequest>,
) -> AppResult<(StatusCode, Json<Sample>)> {
    if req.sample_code.trim().is_empty() {
        return Err(AppError::validation("sample_code must not be empty"));
    }
    if req.sample_type.trim().is_empty() {
        return Err(AppError::validation("sample_type must not be empty"));
    }
    if req.operator_name.trim().is_empty() {
        return Err(AppError::validation("operator_name must not be empty"));
    }

    let status = req.initial_status.clone().unwrap_or_else(|| {
        state_machine::INITIAL_STATUS.to_string()
    });
    state_machine::validate_initial_status(&status)?;

    let mut tx = state.pool.begin().await?;

    // Batch must exist.
    let batch_exists: Option<i64> = sqlx::query_scalar("SELECT id FROM batches WHERE id = ?")
        .bind(req.batch_id)
        .fetch_optional(&mut *tx)
        .await?;
    if batch_exists.is_none() {
        return Err(AppError::validation(format!(
            "batch {} does not exist",
            req.batch_id
        )));
    }

    // Duplicate sample code guard.
    let dup: Option<i64> = sqlx::query_scalar("SELECT id FROM samples WHERE sample_code = ?")
        .bind(&req.sample_code)
        .fetch_optional(&mut *tx)
        .await?;
    if dup.is_some() {
        return Err(AppError::conflict(
            "DUPLICATE_SAMPLE_CODE",
            format!("sample_code '{}' already exists", req.sample_code),
        ));
    }

    // Location validation and occupancy check.
    if let Some(loc_id) = req.location_id {
        occupancy::ensure_location_exists(&mut tx, loc_id).await?;
        occupancy::ensure_slot_free(&mut tx, loc_id, None).await?;
    }

    let handled_at = now();
    let sample_id: i64 = sqlx::query_scalar(
        "INSERT INTO samples (sample_code, batch_id, sample_type, current_status, location_id, last_handled_at) \
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&req.sample_code)
    .bind(req.batch_id)
    .bind(&req.sample_type)
    .bind(&status)
    .bind(req.location_id)
    .bind(&handled_at)
    .fetch_one(&mut *tx)
    .await?;

    insert_status_log(
        &mut tx,
        sample_id,
        None,
        &status,
        "created",
        &req.operator_name,
        req.note.as_deref(),
    )
    .await?;

    write_audit(
        &mut tx,
        "sample",
        sample_id,
        "created",
        &req.operator_name,
        None,
        Some(json!({
            "sample_code": req.sample_code,
            "current_status": status,
            "location_id": req.location_id,
        })),
        None,
    )
    .await?;

    tx.commit().await?;

    let sample = Sample {
        id: sample_id,
        sample_code: req.sample_code,
        batch_id: req.batch_id,
        sample_type: req.sample_type,
        current_status: status,
        location_id: req.location_id,
        last_handled_at: handled_at,
    };
    Ok((StatusCode::CREATED, Json(sample)))
}

/// `POST /api/v1/samples/bulk-import` — import many samples atomically.
///
/// The entire batch is rolled back if any sample code is duplicated, any
/// location is invalid/occupied, any sample type is empty, or any initial
/// status is illegal. On success each sample gets a `created` status log and a
/// `created` audit event.
pub async fn bulk_import(
    State(state): State<AppState>,
    Json(req): Json<BulkImportRequest>,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    if req.operator_name.trim().is_empty() {
        return Err(AppError::validation("operator_name must not be empty"));
    }
    if req.samples.is_empty() {
        return Err(AppError::validation("samples must not be empty"));
    }

    let mut tx = state.pool.begin().await?;

    let batch_exists: Option<i64> = sqlx::query_scalar("SELECT id FROM batches WHERE id = ?")
        .bind(req.batch_id)
        .fetch_optional(&mut *tx)
        .await?;
    if batch_exists.is_none() {
        return Err(AppError::validation(format!(
            "batch {} does not exist",
            req.batch_id
        )));
    }

    // Detect duplicate codes *within* the payload before touching the DB.
    let mut seen = std::collections::HashSet::new();
    for (idx, item) in req.samples.iter().enumerate() {
        if !seen.insert(item.sample_code.clone()) {
            return Err(AppError::conflict(
                "DUPLICATE_SAMPLE_CODE",
                format!("duplicate sample_code '{}' within payload", item.sample_code),
            )
            .with_details(json!({ "index": idx, "sample_code": item.sample_code })));
        }
    }

    // Track slots claimed within this import so two items can't grab the same.
    let mut claimed_slots = std::collections::HashSet::new();
    let mut created_ids = Vec::with_capacity(req.samples.len());

    for (idx, item) in req.samples.iter().enumerate() {
        let detail = |extra: serde_json::Value| json!({ "index": idx, "sample_code": item.sample_code, "info": extra });

        if item.sample_type.trim().is_empty() {
            return Err(AppError::validation(format!(
                "sample_type must not be empty (index {idx})"
            ))
            .with_details(detail(json!({}))));
        }

        let status = item
            .initial_status
            .clone()
            .unwrap_or_else(|| state_machine::INITIAL_STATUS.to_string());
        if state_machine::validate_initial_status(&status).is_err() {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_INITIAL_STATUS",
                format!("illegal initial status '{status}' (index {idx})"),
            )
            .with_details(detail(json!({ "initial_status": status }))));
        }

        // Duplicate against existing rows.
        let dup: Option<i64> = sqlx::query_scalar("SELECT id FROM samples WHERE sample_code = ?")
            .bind(&item.sample_code)
            .fetch_optional(&mut *tx)
            .await?;
        if dup.is_some() {
            return Err(AppError::conflict(
                "DUPLICATE_SAMPLE_CODE",
                format!("sample_code '{}' already exists", item.sample_code),
            )
            .with_details(detail(json!({}))));
        }

        if let Some(loc_id) = item.location_id {
            occupancy::ensure_location_exists(&mut tx, loc_id).await?;
            if !claimed_slots.insert(loc_id) {
                return Err(AppError::conflict(
                    "LOCATION_OCCUPIED",
                    format!("location {loc_id} claimed twice within import"),
                )
                .with_details(detail(json!({ "location_id": loc_id }))));
            }
            occupancy::ensure_slot_free(&mut tx, loc_id, None).await?;
        }

        let handled_at = now();
        let sample_id: i64 = sqlx::query_scalar(
            "INSERT INTO samples (sample_code, batch_id, sample_type, current_status, location_id, last_handled_at) \
             VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(&item.sample_code)
        .bind(req.batch_id)
        .bind(&item.sample_type)
        .bind(&status)
        .bind(item.location_id)
        .bind(&handled_at)
        .fetch_one(&mut *tx)
        .await?;

        insert_status_log(
            &mut tx,
            sample_id,
            None,
            &status,
            "created",
            &req.operator_name,
            None,
        )
        .await?;

        write_audit(
            &mut tx,
            "sample",
            sample_id,
            "created",
            &req.operator_name,
            None,
            Some(json!({
                "sample_code": item.sample_code,
                "current_status": status,
                "location_id": item.location_id,
            })),
            None,
        )
        .await?;

        created_ids.push(sample_id);
    }

    tx.commit().await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "imported_count": created_ids.len(),
            "sample_ids": created_ids,
        })),
    ))
}

/// `PUT /api/v1/samples/:id/status` — advance a sample's status.
pub async fn update_status(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateStatusRequest>,
) -> AppResult<Json<Sample>> {
    if req.operator_name.trim().is_empty() {
        return Err(AppError::validation("operator_name must not be empty"));
    }

    let mut tx = state.pool.begin().await?;

    let sample = fetch_sample(&mut tx, id).await?;

    // Enforce the ordered state machine.
    state_machine::validate_transition(&sample.current_status, &req.to_status)?;

    // Active issues block archival.
    occupancy::ensure_no_active_issue_for_archive(&mut tx, id, &req.to_status).await?;

    // Guard: current_status must match the last status log's to_status, i.e.
    // the log chain is consistent with the stored status.
    let last_to: Option<String> = sqlx::query_scalar(
        "SELECT to_status FROM status_logs WHERE sample_id = ? ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(last) = last_to {
        if last != sample.current_status {
            return Err(AppError::conflict(
                "STATUS_LOG_INCONSISTENT",
                "stored status does not match the latest status log",
            )
            .with_details(json!({
                "current_status": sample.current_status,
                "last_log_status": last,
            })));
        }
    }

    let handled_at = now();
    // Archiving physically releases the storage slot: the row's location_id is
    // cleared so archived samples never occupy a location. The move history is
    // preserved in audit events. Non-archiving updates keep the location.
    if req.to_status == "archived" {
        sqlx::query(
            "UPDATE samples SET current_status = ?, location_id = NULL, last_handled_at = ? WHERE id = ?",
        )
        .bind(&req.to_status)
        .bind(&handled_at)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("UPDATE samples SET current_status = ?, last_handled_at = ? WHERE id = ?")
            .bind(&req.to_status)
            .bind(&handled_at)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }

    insert_status_log(
        &mut tx,
        id,
        Some(&sample.current_status),
        &req.to_status,
        "status_update",
        &req.operator_name,
        req.note.as_deref(),
    )
    .await?;

    write_audit(
        &mut tx,
        "sample",
        id,
        "status_update",
        &req.operator_name,
        Some(json!({ "current_status": sample.current_status })),
        Some(json!({ "current_status": req.to_status })),
        req.note.as_deref(),
    )
    .await?;

    tx.commit().await?;

    let released_location = if req.to_status == "archived" {
        None
    } else {
        sample.location_id
    };
    let updated = Sample {
        current_status: req.to_status,
        last_handled_at: handled_at,
        location_id: released_location,
        ..sample
    };
    Ok(Json(updated))
}

/// `PUT /api/v1/samples/:id/location` — move a sample to a new location (or
/// clear it with `location_id: null`). Records old/new location for audit.
pub async fn move_location(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<MoveLocationRequest>,
) -> AppResult<Json<Sample>> {
    if req.operator_name.trim().is_empty() {
        return Err(AppError::validation("operator_name must not be empty"));
    }

    let mut tx = state.pool.begin().await?;

    let sample = fetch_sample(&mut tx, id).await?;

    if sample.current_status == "archived" {
        return Err(AppError::conflict(
            "SAMPLE_ARCHIVED",
            "archived samples cannot be moved",
        ));
    }

    if let Some(loc_id) = req.location_id {
        occupancy::ensure_location_exists(&mut tx, loc_id).await?;
        occupancy::ensure_slot_free(&mut tx, loc_id, Some(id)).await?;
    }

    let handled_at = now();
    sqlx::query("UPDATE samples SET location_id = ?, last_handled_at = ? WHERE id = ?")
        .bind(req.location_id)
        .bind(&handled_at)
        .bind(id)
        .execute(&mut *tx)
        .await?;

    write_audit(
        &mut tx,
        "sample",
        id,
        "location_move",
        &req.operator_name,
        Some(json!({ "location_id": sample.location_id })),
        Some(json!({ "location_id": req.location_id })),
        req.reason.as_deref(),
    )
    .await?;

    tx.commit().await?;

    let updated = Sample {
        location_id: req.location_id,
        last_handled_at: handled_at,
        ..sample
    };
    Ok(Json(updated))
}

/// `GET /api/v1/batches/:id/samples` — all samples in a batch.
pub async fn list_by_batch(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<Vec<Sample>>> {
    let mut conn = state.pool.acquire().await?;

    let batch_exists: Option<i64> = sqlx::query_scalar("SELECT id FROM batches WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    if batch_exists.is_none() {
        return Err(AppError::not_found("batch"));
    }

    let samples: Vec<Sample> = sqlx::query_as(
        "SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at \
         FROM samples WHERE batch_id = ? ORDER BY id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;

    Ok(Json(samples))
}

#[derive(Debug, Deserialize)]
pub struct StatusFilter {
    pub status: String,
}

/// `GET /api/v1/samples?status=...` — filter samples by status.
pub async fn list_by_status(
    State(state): State<AppState>,
    Query(filter): Query<StatusFilter>,
) -> AppResult<Json<Vec<Sample>>> {
    if !state_machine::is_valid_status(&filter.status) {
        return Err(AppError::validation(format!(
            "unknown status '{}'",
            filter.status
        )));
    }

    let mut conn = state.pool.acquire().await?;
    let samples: Vec<Sample> = sqlx::query_as(
        "SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at \
         FROM samples WHERE current_status = ? ORDER BY id",
    )
    .bind(&filter.status)
    .fetch_all(&mut *conn)
    .await?;

    Ok(Json(samples))
}

/// `GET /api/v1/samples/:id/status-logs` — full ordered status history.
pub async fn status_logs(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<Vec<StatusLog>>> {
    let mut conn = state.pool.acquire().await?;

    let sample_exists: Option<i64> = sqlx::query_scalar("SELECT id FROM samples WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    if sample_exists.is_none() {
        return Err(AppError::not_found("sample"));
    }

    let logs: Vec<StatusLog> = sqlx::query_as(
        "SELECT id, sample_id, from_status, to_status, action, operator_name, note, created_at \
         FROM status_logs WHERE sample_id = ? ORDER BY id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;

    Ok(Json(logs))
}

// --- internal helpers --------------------------------------------------------

/// Fetch a sample by id or return a 404.
pub(crate) async fn fetch_sample(
    conn: &mut sqlx::SqliteConnection,
    id: i64,
) -> AppResult<Sample> {
    let sample: Option<Sample> = sqlx::query_as(
        "SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at \
         FROM samples WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    sample.ok_or_else(|| AppError::not_found("sample"))
}

async fn insert_status_log(
    conn: &mut sqlx::SqliteConnection,
    sample_id: i64,
    from_status: Option<&str>,
    to_status: &str,
    action: &str,
    operator_name: &str,
    note: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO status_logs \
         (sample_id, from_status, to_status, action, operator_name, note, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(sample_id)
    .bind(from_status)
    .bind(to_status)
    .bind(action)
    .bind(operator_name)
    .bind(note)
    .bind(now())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

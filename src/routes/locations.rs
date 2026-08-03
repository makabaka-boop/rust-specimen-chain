//! Storage-location creation and location-scoped queries.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::json;

use crate::error::{AppError, AppResult};
use crate::models::{AuditEvent, CreateLocationRequest, Location, Sample};
use crate::routes::helpers::now;
use crate::AppState;

/// `POST /api/v1/locations` — create a storage location (unique physical slot).
pub async fn create_location(
    State(state): State<AppState>,
    Json(req): Json<CreateLocationRequest>,
) -> AppResult<(StatusCode, Json<Location>)> {
    for (field, value) in [
        ("area", &req.area),
        ("freezer_code", &req.freezer_code),
        ("shelf_code", &req.shelf_code),
        ("slot_code", &req.slot_code),
    ] {
        if value.trim().is_empty() {
            return Err(AppError::validation(format!("{field} must not be empty")));
        }
    }

    let mut conn = state.pool.acquire().await?;

    let dup: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM locations \
         WHERE area = ? AND freezer_code = ? AND shelf_code = ? AND slot_code = ?",
    )
    .bind(&req.area)
    .bind(&req.freezer_code)
    .bind(&req.shelf_code)
    .bind(&req.slot_code)
    .fetch_optional(&mut *conn)
    .await?;
    if dup.is_some() {
        return Err(AppError::conflict(
            "DUPLICATE_LOCATION",
            "a location with the same area/freezer/shelf/slot already exists",
        ));
    }

    let created_at = now();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO locations (area, freezer_code, shelf_code, slot_code, created_at) \
         VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&req.area)
    .bind(&req.freezer_code)
    .bind(&req.shelf_code)
    .bind(&req.slot_code)
    .bind(&created_at)
    .fetch_one(&mut *conn)
    .await?;

    let location = Location {
        id,
        area: req.area,
        freezer_code: req.freezer_code,
        shelf_code: req.shelf_code,
        slot_code: req.slot_code,
        created_at,
    };
    Ok((StatusCode::CREATED, Json(location)))
}

/// `GET /api/v1/locations/:id/current-sample` — the current non-archived
/// sample occupying this location, if any.
pub async fn current_sample(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let mut conn = state.pool.acquire().await?;

    let loc: Option<i64> = sqlx::query_scalar("SELECT id FROM locations WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    if loc.is_none() {
        return Err(AppError::not_found("location"));
    }

    let sample: Option<Sample> = sqlx::query_as(
        "SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at \
         FROM samples WHERE location_id = ? AND current_status != 'archived'",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;

    // The location query also surfaces the recent move-in/move-out trail so
    // callers get occupancy and history in a single request.
    let recent_movements = fetch_recent_movements(&mut conn, id).await?;

    Ok(Json(json!({
        "location_id": id,
        "occupied": sample.is_some(),
        "sample": sample,
        "recent_movements": recent_movements,
    })))
}

/// `GET /api/v1/locations/:id/movements` — the 10 most recent move-in/move-out
/// audit events for this location.
pub async fn movements(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<Vec<AuditEvent>>> {
    let mut conn = state.pool.acquire().await?;

    let loc: Option<i64> = sqlx::query_scalar("SELECT id FROM locations WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    if loc.is_none() {
        return Err(AppError::not_found("location"));
    }

    let events = fetch_recent_movements(&mut conn, id).await?;
    Ok(Json(events))
}

/// The 10 most recent move-in / move-out audit events touching `location_id`,
/// newest first. Movements are recorded as `sample` audit events whose
/// old/new value payloads carry the location id in `location_id`.
async fn fetch_recent_movements(
    conn: &mut sqlx::SqliteConnection,
    location_id: i64,
) -> AppResult<Vec<AuditEvent>> {
    let json_needle = format!("%\"location_id\":{location_id}%");

    let events: Vec<AuditEvent> = sqlx::query_as(
        "SELECT id, entity_type, entity_id, action, operator_name, old_value, new_value, reason, created_at \
         FROM audit_events \
         WHERE entity_type = 'sample' AND action IN ('location_move', 'created') \
           AND (COALESCE(old_value,'') LIKE ? OR COALESCE(new_value,'') LIKE ?) \
         ORDER BY id DESC LIMIT 10",
    )
    .bind(&json_needle)
    .bind(&json_needle)
    .fetch_all(&mut *conn)
    .await?;

    Ok(events)
}

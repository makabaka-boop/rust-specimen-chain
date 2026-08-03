//! Issue flagging/resolution and batch-level issue statistics.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::json;

use crate::error::{AppError, AppResult};
use crate::models::{FlagIssueRequest, Issue, ResolveIssueRequest};
use crate::routes::helpers::{now, write_audit};
use crate::routes::samples::fetch_sample;
use crate::AppState;

/// `POST /api/v1/samples/:id/issues` — raise an issue flag against a sample.
///
/// A sample may hold at most one active issue of a given `issue_type`.
pub async fn flag_issue(
    State(state): State<AppState>,
    Path(sample_id): Path<i64>,
    Json(req): Json<FlagIssueRequest>,
) -> AppResult<(StatusCode, Json<Issue>)> {
    if req.issue_type.trim().is_empty() {
        return Err(AppError::validation("issue_type must not be empty"));
    }
    if req.operator_name.trim().is_empty() {
        return Err(AppError::validation("operator_name must not be empty"));
    }

    let mut tx = state.pool.begin().await?;

    // Sample must exist.
    let sample = fetch_sample(&mut tx, sample_id).await?;

    // Archived samples are frozen: no new active issues may be raised against
    // them (mirrors the archived location-move block).
    if sample.current_status == "archived" {
        return Err(AppError::conflict(
            "SAMPLE_ARCHIVED",
            "archived samples cannot receive new active issues",
        ));
    }

    // At most one active issue per (sample, issue_type).
    let dup: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM issues WHERE sample_id = ? AND issue_type = ? AND active = 1",
    )
    .bind(sample_id)
    .bind(&req.issue_type)
    .fetch_optional(&mut *tx)
    .await?;
    if dup.is_some() {
        return Err(AppError::conflict(
            "DUPLICATE_ACTIVE_ISSUE",
            format!(
                "an active '{}' issue already exists for this sample",
                req.issue_type
            ),
        ));
    }

    let created_at = now();
    let issue_id: i64 = sqlx::query_scalar(
        "INSERT INTO issues (sample_id, issue_type, description, active, created_at, resolved_at) \
         VALUES (?, ?, ?, 1, ?, NULL) RETURNING id",
    )
    .bind(sample_id)
    .bind(&req.issue_type)
    .bind(&req.description)
    .bind(&created_at)
    .fetch_one(&mut *tx)
    .await?;

    write_audit(
        &mut tx,
        "issue",
        issue_id,
        "flagged",
        &req.operator_name,
        None,
        Some(json!({
            "sample_id": sample_id,
            "issue_type": req.issue_type,
            "description": req.description,
        })),
        None,
    )
    .await?;

    tx.commit().await?;

    let issue = Issue {
        id: issue_id,
        sample_id,
        issue_type: req.issue_type,
        description: req.description,
        active: true,
        created_at,
        resolved_at: None,
    };
    Ok((StatusCode::CREATED, Json(issue)))
}

/// `POST /api/v1/issues/:id/resolve` — resolve an active issue, recording who
/// resolved it and why.
pub async fn resolve_issue(
    State(state): State<AppState>,
    Path(issue_id): Path<i64>,
    Json(req): Json<ResolveIssueRequest>,
) -> AppResult<Json<Issue>> {
    let operator_name = req.operator_name.unwrap_or_default();
    let reason = req.reason.unwrap_or_default();
    if operator_name.trim().is_empty() {
        return Err(AppError::validation("operator_name must not be empty"));
    }
    if reason.trim().is_empty() {
        return Err(AppError::validation("reason must not be empty"));
    }

    let mut tx = state.pool.begin().await?;

    let issue: Option<Issue> = sqlx::query_as(
        "SELECT id, sample_id, issue_type, description, active, created_at, resolved_at \
         FROM issues WHERE id = ?",
    )
    .bind(issue_id)
    .fetch_optional(&mut *tx)
    .await?;
    let issue = issue.ok_or_else(|| AppError::not_found("issue"))?;

    if !issue.active {
        return Err(AppError::conflict(
            "ISSUE_ALREADY_RESOLVED",
            "issue is already resolved",
        ));
    }

    let resolved_at = now();
    sqlx::query("UPDATE issues SET active = 0, resolved_at = ? WHERE id = ?")
        .bind(&resolved_at)
        .bind(issue_id)
        .execute(&mut *tx)
        .await?;

    write_audit(
        &mut tx,
        "issue",
        issue_id,
        "resolved",
        &operator_name,
        Some(json!({ "active": true })),
        Some(json!({ "active": false, "resolved_at": resolved_at })),
        Some(&reason),
    )
    .await?;

    tx.commit().await?;

    Ok(Json(Issue {
        active: false,
        resolved_at: Some(resolved_at),
        ..issue
    }))
}

/// `GET /api/v1/batches/:id/issue-stats` — issue statistics for a batch.
pub async fn batch_issue_stats(
    State(state): State<AppState>,
    Path(batch_id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let mut conn = state.pool.acquire().await?;

    let batch_exists: Option<i64> = sqlx::query_scalar("SELECT id FROM batches WHERE id = ?")
        .bind(batch_id)
        .fetch_optional(&mut *conn)
        .await?;
    if batch_exists.is_none() {
        return Err(AppError::not_found("batch"));
    }

    let total_samples: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM samples WHERE batch_id = ?")
            .bind(batch_id)
            .fetch_one(&mut *conn)
            .await?;

    let total_issues: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM issues i JOIN samples s ON i.sample_id = s.id WHERE s.batch_id = ?",
    )
    .bind(batch_id)
    .fetch_one(&mut *conn)
    .await?;

    let active_issues: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM issues i JOIN samples s ON i.sample_id = s.id \
         WHERE s.batch_id = ? AND i.active = 1",
    )
    .bind(batch_id)
    .fetch_one(&mut *conn)
    .await?;

    // Already-resolved issues (active = 0), i.e. the retained handling history.
    let resolved_issues: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM issues i JOIN samples s ON i.sample_id = s.id \
         WHERE s.batch_id = ? AND i.active = 0",
    )
    .bind(batch_id)
    .fetch_one(&mut *conn)
    .await?;

    let samples_with_active: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT i.sample_id) FROM issues i JOIN samples s ON i.sample_id = s.id \
         WHERE s.batch_id = ? AND i.active = 1",
    )
    .bind(batch_id)
    .fetch_one(&mut *conn)
    .await?;

    // Samples currently blocked from archiving: they carry an active issue and
    // are not yet archived (reuses the same active-issue archive-block rule).
    let archive_blocked_samples: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT i.sample_id) FROM issues i JOIN samples s ON i.sample_id = s.id \
         WHERE s.batch_id = ? AND i.active = 1 AND s.current_status != 'archived'",
    )
    .bind(batch_id)
    .fetch_one(&mut *conn)
    .await?;

    // Active issues grouped by type.
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT i.issue_type, COUNT(*) FROM issues i JOIN samples s ON i.sample_id = s.id \
         WHERE s.batch_id = ? AND i.active = 1 GROUP BY i.issue_type ORDER BY i.issue_type",
    )
    .bind(batch_id)
    .fetch_all(&mut *conn)
    .await?;
    let active_by_type: serde_json::Map<String, serde_json::Value> = rows
        .into_iter()
        .map(|(t, c)| (t, json!(c)))
        .collect();

    Ok(Json(json!({
        "batch_id": batch_id,
        "total_samples": total_samples,
        "total_issues": total_issues,
        "active_issues": active_issues,
        "resolved_issues": resolved_issues,
        "samples_with_active_issues": samples_with_active,
        "archive_blocked_samples": archive_blocked_samples,
        "active_by_type": active_by_type,
    })))
}

/// `GET /api/v1/batches/:id/issues` — issue detail for a batch.
///
/// Each row joins the issue with its sample so callers get the sample code and
/// its current status alongside the issue's lifecycle fields.
pub async fn batch_issue_detail(
    State(state): State<AppState>,
    Path(batch_id): Path<i64>,
) -> AppResult<Json<Vec<serde_json::Value>>> {
    let mut conn = state.pool.acquire().await?;

    let batch_exists: Option<i64> = sqlx::query_scalar("SELECT id FROM batches WHERE id = ?")
        .bind(batch_id)
        .fetch_optional(&mut *conn)
        .await?;
    if batch_exists.is_none() {
        return Err(AppError::not_found("batch"));
    }

    // (sample_code, issue_type, description, created_at, resolved_at, active, current_status)
    let rows: Vec<(String, String, Option<String>, String, Option<String>, bool, String)> =
        sqlx::query_as(
            "SELECT s.sample_code, i.issue_type, i.description, i.created_at, i.resolved_at, \
                    i.active, s.current_status \
             FROM issues i JOIN samples s ON i.sample_id = s.id \
             WHERE s.batch_id = ? ORDER BY i.id",
        )
        .bind(batch_id)
        .fetch_all(&mut *conn)
        .await?;

    let details: Vec<serde_json::Value> = rows
        .into_iter()
        .map(
            |(sample_code, issue_type, description, created_at, resolved_at, active, current_status)| {
                json!({
                    "sample_code": sample_code,
                    "issue_type": issue_type,
                    "description": description,
                    "active": active,
                    "created_at": created_at,
                    "resolved_at": resolved_at,
                    "current_status": current_status,
                })
            },
        )
        .collect();

    Ok(Json(details))
}

//! Batch creation handler.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde_json::json;

use crate::error::{AppError, AppResult};
use crate::models::{Batch, CreateBatchRequest};
use crate::routes::helpers::{now, write_audit};
use crate::AppState;

/// `POST /api/v1/batches` — create a new batch.
pub async fn create_batch(
    State(state): State<AppState>,
    Json(req): Json<CreateBatchRequest>,
) -> AppResult<(StatusCode, Json<Batch>)> {
    if req.batch_code.trim().is_empty() {
        return Err(AppError::validation("batch_code must not be empty"));
    }
    if req.project_name.trim().is_empty() {
        return Err(AppError::validation("project_name must not be empty"));
    }
    if req.owner_name.trim().is_empty() {
        return Err(AppError::validation("owner_name must not be empty"));
    }

    let created_at = now();
    let mut conn = state.pool.acquire().await?;

    // Reject duplicate batch codes with a specific conflict.
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM batches WHERE batch_code = ?")
        .bind(&req.batch_code)
        .fetch_optional(&mut *conn)
        .await?;
    if exists.is_some() {
        return Err(AppError::conflict(
            "DUPLICATE_BATCH_CODE",
            format!("batch_code '{}' already exists", req.batch_code),
        ));
    }

    let id: i64 = sqlx::query_scalar(
        "INSERT INTO batches (batch_code, project_name, owner_name, created_at, remark) \
         VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&req.batch_code)
    .bind(&req.project_name)
    .bind(&req.owner_name)
    .bind(&created_at)
    .bind(&req.remark)
    .fetch_one(&mut *conn)
    .await?;

    write_audit(
        &mut conn,
        "batch",
        id,
        "created",
        &req.owner_name,
        None,
        Some(json!({
            "batch_code": req.batch_code,
            "project_name": req.project_name,
            "owner_name": req.owner_name,
        })),
        None,
    )
    .await?;

    let batch = Batch {
        id,
        batch_code: req.batch_code,
        project_name: req.project_name,
        owner_name: req.owner_name,
        created_at,
        remark: req.remark,
    };

    Ok((StatusCode::CREATED, Json(batch)))
}

//! 批次相关接口：创建批次、按批次查询样本、批次异常统计。

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::db;
use crate::error::{ApiJson, AppError};
use crate::models::{Batch, CreateBatchRequest};
use crate::util::now_rfc3339;
use crate::validate::{optional_trimmed, require_non_empty};

/// POST /api/v1/batches 创建批次。
pub async fn create_batch(
    State(pool): State<SqlitePool>,
    ApiJson(req): ApiJson<CreateBatchRequest>,
) -> Result<(StatusCode, Json<Batch>), AppError> {
    let batch_code = require_non_empty(&req.batch_code, "batch_code")?;
    let project_name = require_non_empty(&req.project_name, "project_name")?;
    let owner_name = require_non_empty(&req.owner_name, "owner_name")?;
    let remark = optional_trimmed(req.remark.as_deref());

    if db::batches::find_batch_by_code(&pool, &batch_code)
        .await?
        .is_some()
    {
        return Err(AppError::conflict(
            "BATCH_CODE_EXISTS",
            format!("batch_code {batch_code} already exists"),
            json!({"batch_code": batch_code}),
        ));
    }

    let now = now_rfc3339();
    let operator = optional_trimmed(req.operator_name.as_deref()).unwrap_or_else(|| owner_name.clone());

    let mut tx = pool.begin().await?;
    let id = db::batches::insert_batch(
        &mut *tx,
        &batch_code,
        &project_name,
        &owner_name,
        remark.as_deref(),
        &now,
    )
    .await?;
    db::audits::insert_audit(
        &mut *tx,
        "batch",
        id,
        "create",
        &operator,
        None,
        Some(
            json!({
                "batch_code": batch_code,
                "project_name": project_name,
                "owner_name": owner_name,
            })
            .to_string(),
        )
        .as_deref(),
        None,
        &now,
    )
    .await?;
    tx.commit().await?;

    let batch = db::batches::find_batch_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::internal("batch missing after insert"))?;
    Ok((StatusCode::CREATED, Json(batch)))
}

/// GET /api/v1/batches/:id/samples 按批次查询样本。
pub async fn list_batch_samples(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, AppError> {
    let batch = db::batches::find_batch_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::not_found("BATCH_NOT_FOUND", format!("batch {id} not found")))?;
    let samples = db::samples::list_samples_by_batch(&pool, id).await?;
    let count = samples.len();
    Ok(Json(json!({
        "batch": batch,
        "samples": samples,
        "count": count,
    })))
}

/// GET /api/v1/batches/:id/issues 按批次查询异常明细
/// （样本编号、异常类型、描述、创建时间、解除时间、当前样本状态）。
pub async fn list_batch_issues(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, AppError> {
    db::batches::find_batch_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::not_found("BATCH_NOT_FOUND", format!("batch {id} not found")))?;
    let issues = db::issues::list_issue_details_for_batch(&pool, id).await?;
    let count = issues.len();
    Ok(Json(json!({
        "batch_id": id,
        "issues": issues,
        "count": count,
    })))
}

/// GET /api/v1/batches/:id/issue_stats 批次异常统计。
pub async fn batch_issue_stats(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, AppError> {
    db::batches::find_batch_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::not_found("BATCH_NOT_FOUND", format!("batch {id} not found")))?;

    let samples = db::samples::list_samples_by_batch(&pool, id).await?;
    let samples_with_active_issues =
        db::issues::count_samples_with_active_issues_in_batch(&pool, id).await?;
    let active_issues = db::issues::count_issues_in_batch(&pool, id, true).await?;
    let resolved_issues = db::issues::count_issues_in_batch(&pool, id, false).await?;
    let archival_blocked_samples =
        db::issues::count_archival_blocked_samples_in_batch(&pool, id).await?;
    let by_type_rows = db::issues::active_issue_counts_by_type_in_batch(&pool, id).await?;
    let active_by_type: serde_json::Map<String, Value> = by_type_rows
        .into_iter()
        .map(|(issue_type, n)| (issue_type, json!(n)))
        .collect();

    Ok(Json(json!({
        "batch_id": id,
        "total_samples": samples.len(),
        "samples_with_active_issues": samples_with_active_issues,
        "active_issues": active_issues,
        "resolved_issues": resolved_issues,
        "archival_blocked_samples": archival_blocked_samples,
        "active_by_type": active_by_type,
    })))
}

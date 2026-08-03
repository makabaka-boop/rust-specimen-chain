//! 异常标记接口：新增异常、解除异常。

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde_json::json;
use sqlx::SqlitePool;

use crate::db;
use crate::error::{ApiJson, AppError};
use crate::models::{CreateIssueRequest, IssueFlag, ResolveIssueRequest};
use crate::util::now_rfc3339;
use crate::validate::{optional_trimmed, require_non_empty, require_optional_non_empty};

/// POST /api/v1/samples/:id/issues 为样本新增 active 异常标记。
pub async fn create_issue(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<CreateIssueRequest>,
) -> Result<(StatusCode, Json<IssueFlag>), AppError> {
    let issue_type = require_non_empty(&req.issue_type, "issue_type")?;
    let operator = require_non_empty(&req.operator_name, "operator_name")?;
    let description = optional_trimmed(req.description.as_deref());

    let mut tx = pool.begin().await?;
    let sample = db::samples::find_sample_by_id(&mut *tx, id)
        .await?
        .ok_or_else(|| AppError::not_found("SAMPLE_NOT_FOUND", format!("sample {id} not found")))?;

    // 已归档样本禁止新增 active 异常标记
    if sample.current_status == crate::state_machine::ARCHIVED {
        return Err(AppError::conflict(
            "SAMPLE_ARCHIVED",
            format!("sample {id} is archived and cannot be flagged"),
            json!({"sample_id": id}),
        ));
    }

    // 同一样本同一 issue_type 不能同时存在多个 active 异常
    if let Some(existing) = db::issues::find_active_issue_by_type(&mut *tx, id, &issue_type).await? {
        return Err(AppError::conflict(
            "DUPLICATE_ACTIVE_ISSUE",
            format!("sample {id} already has an active issue of type {issue_type}"),
            json!({
                "sample_id": id,
                "issue_type": issue_type,
                "existing_issue_id": existing.id,
            }),
        ));
    }

    let now = now_rfc3339();
    let issue_id = db::issues::insert_issue(
        &mut *tx,
        id,
        &issue_type,
        description.as_deref(),
        &now,
    )
    .await?;
    db::audits::insert_audit(
        &mut *tx,
        "sample",
        id,
        "issue_created",
        &operator,
        None,
        Some(
            json!({
                "issue_id": issue_id,
                "issue_type": issue_type,
                "description": description,
            })
            .to_string(),
        )
        .as_deref(),
        None,
        &now,
    )
    .await?;
    tx.commit().await?;

    let issue = db::issues::find_issue_by_id(&pool, issue_id)
        .await?
        .ok_or_else(|| AppError::internal("issue missing after insert"))?;
    Ok((StatusCode::CREATED, Json(issue)))
}

/// POST /api/v1/issues/:id/resolve 解除异常标记（active -> false）。
/// 必须填写解除人（operator_name）与解除说明（reason），并写入审计事件。
pub async fn resolve_issue(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<ResolveIssueRequest>,
) -> Result<Json<IssueFlag>, AppError> {
    let operator = require_non_empty(&req.operator_name, "operator_name")?;
    let reason = require_optional_non_empty(req.reason.as_deref(), "reason")?;

    let mut tx = pool.begin().await?;
    let issue = db::issues::find_issue_by_id(&mut *tx, id)
        .await?
        .ok_or_else(|| AppError::not_found("ISSUE_NOT_FOUND", format!("issue {id} not found")))?;
    if !issue.active {
        return Err(AppError::conflict(
            "ISSUE_ALREADY_RESOLVED",
            format!("issue {id} is already resolved"),
            json!({"issue_id": id, "resolved_at": issue.resolved_at}),
        ));
    }

    let now = now_rfc3339();
    db::issues::mark_resolved(&mut *tx, id, &now).await?;
    db::audits::insert_audit(
        &mut *tx,
        "sample",
        issue.sample_id,
        "issue_resolved",
        &operator,
        Some(json!({"issue_id": id, "active": true}).to_string()).as_deref(),
        Some(json!({"issue_id": id, "active": false}).to_string()).as_deref(),
        Some(&reason),
        &now,
    )
    .await?;
    tx.commit().await?;

    let resolved = db::issues::find_issue_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::internal("issue missing after resolve"))?;
    Ok(Json(resolved))
}

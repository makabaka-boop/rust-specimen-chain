//! 审计事件查询接口。

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::db;
use crate::error::AppError;
use crate::models::AuditListQuery;
use crate::validate::optional_trimmed;

/// GET /api/v1/samples/:id/audits?operator_name=...
/// 按样本查询审计事件，可选操作者过滤（按时间倒序）。
pub async fn sample_audits(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    Query(query): Query<AuditListQuery>,
) -> Result<Json<Value>, AppError> {
    db::samples::find_sample_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::not_found("SAMPLE_NOT_FOUND", format!("sample {id} not found")))?;
    let operator = optional_trimmed(query.operator_name.as_deref());
    let audits = db::audits::list_audits_for_sample(&pool, id, operator.as_deref()).await?;
    let count = audits.len();
    Ok(Json(json!({
        "sample_id": id,
        "audits": audits,
        "count": count,
    })))
}

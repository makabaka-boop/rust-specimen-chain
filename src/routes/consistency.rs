//! 一致性自检接口。

use axum::{extract::State, Json};
use serde_json::Value;
use sqlx::SqlitePool;

use crate::consistency;
use crate::error::AppError;

/// GET /api/v1/consistency/check
/// 执行全部一致性检查，按 checks 数组返回每项结果、问题数量与问题明细。
pub async fn consistency_check(State(pool): State<SqlitePool>) -> Result<Json<Value>, AppError> {
    Ok(Json(consistency::run_consistency_checks(&pool).await?))
}

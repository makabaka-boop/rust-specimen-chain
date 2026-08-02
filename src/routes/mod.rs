//! 路由注册：所有接口统一挂在 /api/v1 前缀下。

pub mod audits;
pub mod batches;
pub mod consistency;
pub mod issues;
pub mod locations;
pub mod samples;

use axum::{
    routing::{get, post},
    Router,
};
use sqlx::SqlitePool;

use crate::error::AppError;

pub fn router(pool: SqlitePool) -> Router {
    Router::new()
        // 批次
        .route("/api/v1/batches", post(batches::create_batch))
        .route("/api/v1/batches/:id/samples", get(batches::list_batch_samples))
        .route("/api/v1/batches/:id/issues", get(batches::list_batch_issues))
        .route(
            "/api/v1/batches/:id/issue_stats",
            get(batches::batch_issue_stats),
        )
        // 存放位置
        .route("/api/v1/locations", post(locations::create_location))
        .route(
            "/api/v1/locations/:id/current_sample",
            get(locations::current_sample_at_location),
        )
        .route(
            "/api/v1/locations/:id/history",
            get(locations::location_history),
        )
        // 样本
        .route(
            "/api/v1/samples",
            post(samples::register_sample).get(samples::list_samples),
        )
        .route("/api/v1/samples/import", post(samples::import_samples))
        .route("/api/v1/samples/:id/status", post(samples::update_status))
        .route(
            "/api/v1/samples/:id/location",
            post(samples::change_location),
        )
        .route("/api/v1/samples/:id/logs", get(samples::sample_logs))
        .route("/api/v1/samples/:id/audits", get(audits::sample_audits))
        // 异常标记
        .route("/api/v1/samples/:id/issues", post(issues::create_issue))
        .route("/api/v1/issues/:id/resolve", post(issues::resolve_issue))
        // 一致性自检
        .route(
            "/api/v1/consistency/check",
            get(consistency::consistency_check),
        )
        .fallback(|| async {
            AppError::not_found("NOT_FOUND", "route not found")
        })
        .with_state(pool)
}

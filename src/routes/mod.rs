//! HTTP routing and request handlers.
//!
//! Handlers are grouped by resource into submodules. This module assembles the
//! full router under the `/api/v1` prefix and holds small shared helpers
//! (timestamps and audit-event insertion) reused across handlers.

mod audit;
mod batches;
mod consistency;
mod issues;
mod locations;
mod samples;

use crate::AppState;
use axum::routing::{get, post, put};
use axum::Router;

/// Build the application router. All routes are nested under `/api/v1`.
pub fn router(state: AppState) -> Router {
    let api = Router::new()
        // Batches
        .route("/batches", post(batches::create_batch))
        .route("/batches/:id/samples", get(samples::list_by_batch))
        .route("/batches/:id/issue-stats", get(issues::batch_issue_stats))
        .route("/batches/:id/issues", get(issues::batch_issue_detail))
        // Locations
        .route("/locations", post(locations::create_location))
        .route(
            "/locations/:id/current-sample",
            get(locations::current_sample),
        )
        .route("/locations/:id/movements", get(locations::movements))
        // Samples
        .route("/samples", post(samples::register_sample))
        .route("/samples", get(samples::list_by_status))
        .route("/samples/bulk-import", post(samples::bulk_import))
        .route("/samples/:id/status", put(samples::update_status))
        .route("/samples/:id/location", put(samples::move_location))
        .route("/samples/:id/status-logs", get(samples::status_logs))
        .route("/samples/:id/issues", post(issues::flag_issue))
        // Issues
        .route("/issues/:id/resolve", post(issues::resolve_issue))
        // Audit
        .route("/audit", get(audit::query_audit))
        // Consistency self-check
        .route("/consistency/check", get(consistency::check))
        .with_state(state);

    Router::new().nest("/api/v1", api)
}

// --- Shared helpers ----------------------------------------------------------

pub(crate) mod helpers {
    use crate::error::AppResult;
    use serde_json::Value;
    use sqlx::SqliteConnection;

    /// Current UTC timestamp in RFC 3339 form, used for all `*_at` columns.
    pub fn now() -> String {
        chrono::Utc::now().to_rfc3339()
    }

    /// Insert an audit event. Runs on the caller's connection/transaction so it
    /// participates in surrounding atomicity.
    #[allow(clippy::too_many_arguments)]
    pub async fn write_audit(
        conn: &mut SqliteConnection,
        entity_type: &str,
        entity_id: i64,
        action: &str,
        operator_name: &str,
        old_value: Option<Value>,
        new_value: Option<Value>,
        reason: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "INSERT INTO audit_events \
             (entity_type, entity_id, action, operator_name, old_value, new_value, reason, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(entity_type)
        .bind(entity_id)
        .bind(action)
        .bind(operator_name)
        .bind(old_value.map(|v| v.to_string()))
        .bind(new_value.map(|v| v.to_string()))
        .bind(reason)
        .bind(now())
        .execute(&mut *conn)
        .await?;
        Ok(())
    }
}

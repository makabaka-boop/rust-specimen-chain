//! Audit-event query handler.

use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;

use crate::error::{AppError, AppResult};
use crate::models::AuditEvent;
use crate::AppState;

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    /// Filter by the sample the events concern (`entity_type = 'sample'`).
    pub sample_id: Option<i64>,
    /// Filter by operator.
    pub operator_name: Option<String>,
}

/// `GET /api/v1/audit?sample_id=&operator_name=` — query audit events by
/// sample and/or operator. At least one filter is required.
pub async fn query_audit(
    State(state): State<AppState>,
    Query(q): Query<AuditQuery>,
) -> AppResult<Json<Vec<AuditEvent>>> {
    if q.sample_id.is_none() && q.operator_name.is_none() {
        return Err(AppError::validation(
            "at least one of sample_id or operator_name is required",
        ));
    }

    let mut conn = state.pool.acquire().await?;

    // Build the query dynamically but with bound parameters only.
    let events: Vec<AuditEvent> = match (q.sample_id, q.operator_name.as_deref()) {
        (Some(sid), Some(op)) => {
            sqlx::query_as(
                "SELECT id, entity_type, entity_id, action, operator_name, old_value, new_value, reason, created_at \
                 FROM audit_events \
                 WHERE entity_type = 'sample' AND entity_id = ? AND operator_name = ? \
                 ORDER BY id DESC",
            )
            .bind(sid)
            .bind(op)
            .fetch_all(&mut *conn)
            .await?
        }
        (Some(sid), None) => {
            sqlx::query_as(
                "SELECT id, entity_type, entity_id, action, operator_name, old_value, new_value, reason, created_at \
                 FROM audit_events \
                 WHERE entity_type = 'sample' AND entity_id = ? \
                 ORDER BY id DESC",
            )
            .bind(sid)
            .fetch_all(&mut *conn)
            .await?
        }
        (None, Some(op)) => {
            sqlx::query_as(
                "SELECT id, entity_type, entity_id, action, operator_name, old_value, new_value, reason, created_at \
                 FROM audit_events \
                 WHERE operator_name = ? \
                 ORDER BY id DESC",
            )
            .bind(op)
            .fetch_all(&mut *conn)
            .await?
        }
        (None, None) => unreachable!("guarded above"),
    };

    Ok(Json(events))
}

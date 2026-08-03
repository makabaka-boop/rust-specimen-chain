//! Consistency self-check handler.
//!
//! `GET /api/v1/consistency/check` runs a set of read-only invariant checks
//! over the historical data and reports any drift. It is intended as a
//! pre-delivery / audit tool: it never mutates state.
//!
//! Checks performed:
//! 1. `status_log_consistency` — each sample's `current_status` matches the
//!    `to_status` of its most recent status log.
//! 2. `location_conflict` — no two non-archived samples share a location.
//! 3. `active_issue_missing_audit` — every active issue has a `flagged`
//!    creation audit event.
//! 4. `archived_still_occupying_location` — no archived sample still holds a
//!    `location_id`.
//! 5. `sample_missing_created_log` — every sample (incl. bulk-imported) has a
//!    `created` status log.
//! 6. `location_move_missing_audit` — each non-archived sample's stored
//!    `location_id` matches the location implied by its latest location-bearing
//!    audit event (`created` / `location_move`).

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::error::AppResult;
use crate::AppState;

/// One check's result.
struct Check {
    name: &'static str,
    issues: Vec<Value>,
}

impl Check {
    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "issue_count": self.issues.len(),
            "issues": self.issues,
        })
    }
}

/// `GET /api/v1/consistency/check` — run all invariant checks.
pub async fn check(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let mut conn = state.pool.acquire().await?;

    let checks = vec![
        check_status_log_consistency(&mut conn).await?,
        check_location_conflict(&mut conn).await?,
        check_active_issue_missing_audit(&mut conn).await?,
        check_archived_still_occupying(&mut conn).await?,
        check_sample_missing_created_log(&mut conn).await?,
        check_location_move_missing_audit(&mut conn).await?,
    ];

    let total_issues: usize = checks.iter().map(|c| c.issues.len()).sum();
    let checks_json: Vec<Value> = checks.iter().map(|c| c.to_json()).collect();

    Ok(Json(json!({
        "ok": total_issues == 0,
        "total_issues": total_issues,
        "checks": checks_json,
    })))
}

/// Sample `current_status` diverges from its latest status log `to_status`.
async fn check_status_log_consistency(conn: &mut sqlx::SqliteConnection) -> AppResult<Check> {
    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT s.id, s.sample_code, s.current_status, l.to_status \
         FROM samples s \
         JOIN status_logs l ON l.id = ( \
             SELECT id FROM status_logs WHERE sample_id = s.id ORDER BY id DESC LIMIT 1 \
         ) \
         WHERE s.current_status != l.to_status",
    )
    .fetch_all(&mut *conn)
    .await?;

    let issues = rows
        .into_iter()
        .map(|(sample_id, sample_code, current_status, last_log_status)| {
            json!({
                "sample_id": sample_id,
                "sample_code": sample_code,
                "current_status": current_status,
                "last_log_status": last_log_status,
            })
        })
        .collect();

    Ok(Check {
        name: "status_log_consistency",
        issues,
    })
}

/// Two or more non-archived samples occupy the same location.
async fn check_location_conflict(conn: &mut sqlx::SqliteConnection) -> AppResult<Check> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT location_id, COUNT(*) \
         FROM samples \
         WHERE location_id IS NOT NULL AND current_status != 'archived' \
         GROUP BY location_id HAVING COUNT(*) > 1",
    )
    .fetch_all(&mut *conn)
    .await?;

    let mut issues = Vec::new();
    for (location_id, count) in rows {
        let occupants: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, sample_code FROM samples \
             WHERE location_id = ? AND current_status != 'archived' ORDER BY id",
        )
        .bind(location_id)
        .fetch_all(&mut *conn)
        .await?;
        let sample_codes: Vec<String> = occupants.iter().map(|(_, c)| c.clone()).collect();
        issues.push(json!({
            "location_id": location_id,
            "occupant_count": count,
            "sample_codes": sample_codes,
        }));
    }

    Ok(Check {
        name: "location_conflict",
        issues,
    })
}

/// Active issue without a `flagged` creation audit event.
async fn check_active_issue_missing_audit(conn: &mut sqlx::SqliteConnection) -> AppResult<Check> {
    let rows: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT i.id, i.sample_id, i.issue_type FROM issues i \
         WHERE i.active = 1 AND NOT EXISTS ( \
             SELECT 1 FROM audit_events a \
             WHERE a.entity_type = 'issue' AND a.entity_id = i.id AND a.action = 'flagged' \
         )",
    )
    .fetch_all(&mut *conn)
    .await?;

    let issues = rows
        .into_iter()
        .map(|(issue_id, sample_id, issue_type)| {
            json!({
                "issue_id": issue_id,
                "sample_id": sample_id,
                "issue_type": issue_type,
            })
        })
        .collect();

    Ok(Check {
        name: "active_issue_missing_audit",
        issues,
    })
}

/// Archived sample still holding a location slot.
async fn check_archived_still_occupying(conn: &mut sqlx::SqliteConnection) -> AppResult<Check> {
    let rows: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT id, sample_code, location_id FROM samples \
         WHERE current_status = 'archived' AND location_id IS NOT NULL",
    )
    .fetch_all(&mut *conn)
    .await?;

    let issues = rows
        .into_iter()
        .map(|(sample_id, sample_code, location_id)| {
            json!({
                "sample_id": sample_id,
                "sample_code": sample_code,
                "location_id": location_id,
            })
        })
        .collect();

    Ok(Check {
        name: "archived_still_occupying_location",
        issues,
    })
}

/// Sample lacking a `created` status log (e.g. a bulk-imported sample whose log
/// was never written).
async fn check_sample_missing_created_log(conn: &mut sqlx::SqliteConnection) -> AppResult<Check> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT s.id, s.sample_code FROM samples s \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM status_logs l \
             WHERE l.sample_id = s.id AND l.action = 'created' \
         )",
    )
    .fetch_all(&mut *conn)
    .await?;

    let issues = rows
        .into_iter()
        .map(|(sample_id, sample_code)| {
            json!({
                "sample_id": sample_id,
                "sample_code": sample_code,
            })
        })
        .collect();

    Ok(Check {
        name: "sample_missing_created_log",
        issues,
    })
}

/// A non-archived sample's stored `location_id` disagrees with the location
/// implied by its latest location-bearing audit event, i.e. the location moved
/// without a corresponding audit event.
async fn check_location_move_missing_audit(conn: &mut sqlx::SqliteConnection) -> AppResult<Check> {
    // Only non-archived samples: archived rows have location_id cleared on
    // purpose regardless of their audit trail.
    let samples: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
        "SELECT id, sample_code, location_id FROM samples WHERE current_status != 'archived'",
    )
    .fetch_all(&mut *conn)
    .await?;

    let mut issues = Vec::new();
    for (sample_id, sample_code, location_id) in samples {
        // Latest audit event that carries a location decision for this sample.
        let latest: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT action, new_value FROM audit_events \
             WHERE entity_type = 'sample' AND entity_id = ? \
               AND action IN ('created', 'location_move') \
             ORDER BY id DESC LIMIT 1",
        )
        .bind(sample_id)
        .fetch_optional(&mut *conn)
        .await?;

        let expected_location: Option<i64> = latest
            .as_ref()
            .and_then(|(_, new_value)| new_value.as_ref())
            .and_then(|nv| serde_json::from_str::<Value>(nv).ok())
            .and_then(|v| v.get("location_id").and_then(|l| l.as_i64()));

        if expected_location != location_id {
            issues.push(json!({
                "sample_id": sample_id,
                "sample_code": sample_code,
                "stored_location_id": location_id,
                "audit_location_id": expected_location,
            }));
        }
    }

    Ok(Check {
        name: "location_move_missing_audit",
        issues,
    })
}

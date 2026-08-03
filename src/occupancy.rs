//! Storage-location occupancy checks and active-issue archive guard.
//!
//! Business rules enforced here:
//! - A physical slot (`area`/`freezer_code`/`shelf_code`/`slot_code`, tracked
//!   via `location_id`) may hold at most one non-archived sample at a time.
//!   Archiving a sample releases its slot.
//! - A sample carrying an active issue flag may not enter `archived`.
//!
//! These application-level checks give friendly, specific errors; the
//! `idx_active_location` unique index in the schema is the last-resort guard.

use crate::error::{AppError, AppResult};
use sqlx::{Sqlite, SqliteConnection};

/// Ensure `location_id` refers to an existing location. Returns the id back for
/// chaining convenience.
pub async fn ensure_location_exists(
    conn: &mut SqliteConnection,
    location_id: i64,
) -> AppResult<i64> {
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM locations WHERE id = ?")
        .bind(location_id)
        .fetch_optional(&mut *conn)
        .await?;
    exists.ok_or_else(|| AppError::validation(format!("location {location_id} does not exist")))
}

/// Ensure the given slot is free for a non-archived sample.
///
/// `exclude_sample_id` lets a sample keep its own slot during status updates /
/// re-checks without colliding with itself.
pub async fn ensure_slot_free(
    conn: &mut SqliteConnection,
    location_id: i64,
    exclude_sample_id: Option<i64>,
) -> AppResult<()> {
    let occupant: Option<(i64, String)> = sqlx::query_as::<Sqlite, (i64, String)>(
        "SELECT id, sample_code FROM samples \
         WHERE location_id = ? AND current_status != 'archived' AND id != ?",
    )
    .bind(location_id)
    .bind(exclude_sample_id.unwrap_or(-1))
    .fetch_optional(&mut *conn)
    .await?;

    if let Some((occupant_id, occupant_code)) = occupant {
        return Err(AppError::conflict(
            "LOCATION_OCCUPIED",
            format!("location {location_id} already holds an active sample"),
        )
        .with_details(serde_json::json!({
            "location_id": location_id,
            "occupied_by_sample_id": occupant_id,
            "occupied_by_sample_code": occupant_code,
        })));
    }
    Ok(())
}

/// Guard against archiving a sample that still has an active issue.
pub async fn ensure_no_active_issue_for_archive(
    conn: &mut SqliteConnection,
    sample_id: i64,
    to_status: &str,
) -> AppResult<()> {
    if to_status != "archived" {
        return Ok(());
    }
    let active_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM issues WHERE sample_id = ? AND active = 1")
            .bind(sample_id)
            .fetch_one(&mut *conn)
            .await?;

    if active_count > 0 {
        return Err(AppError::conflict(
            "ACTIVE_ISSUE_BLOCKS_ARCHIVE",
            "sample has active issues and cannot be archived",
        )
        .with_details(serde_json::json!({
            "sample_id": sample_id,
            "active_issue_count": active_count,
        })));
    }
    Ok(())
}

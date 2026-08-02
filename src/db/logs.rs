//! 状态日志表访问，以及位置迁入/迁出记录查询。

use crate::error::AppError;
use crate::models::{LocationHistoryEntry, StatusLog};
use sqlx::{Executor, Row, Sqlite};

#[allow(clippy::too_many_arguments)]
pub async fn insert_log<'e, E>(
    exec: E,
    sample_id: i64,
    from_status: Option<&str>,
    to_status: &str,
    action: &str,
    operator_name: &str,
    note: Option<&str>,
    from_location_id: Option<i64>,
    to_location_id: Option<i64>,
    created_at: &str,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let res = sqlx::query(
        "INSERT INTO status_logs \
         (sample_id, from_status, to_status, action, operator_name, note, \
          from_location_id, to_location_id, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(sample_id)
    .bind(from_status)
    .bind(to_status)
    .bind(action)
    .bind(operator_name)
    .bind(note)
    .bind(from_location_id)
    .bind(to_location_id)
    .bind(created_at)
    .execute(exec)
    .await?;
    Ok(res.last_insert_rowid())
}

/// 样本的完整状态日志（按时间正序）。
pub async fn list_logs_for_sample<'e, E>(
    exec: E,
    sample_id: i64,
) -> Result<Vec<StatusLog>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let logs = sqlx::query_as::<_, StatusLog>(
        "SELECT * FROM status_logs WHERE sample_id = ? ORDER BY id",
    )
    .bind(sample_id)
    .fetch_all(exec)
    .await?;
    Ok(logs)
}

/// 样本的最后一条状态日志（用于 current_status 一致性校验）。
pub async fn find_last_log_for_sample<'e, E>(
    exec: E,
    sample_id: i64,
) -> Result<Option<StatusLog>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let log = sqlx::query_as::<_, StatusLog>(
        "SELECT * FROM status_logs WHERE sample_id = ? ORDER BY id DESC LIMIT 1",
    )
    .bind(sample_id)
    .fetch_optional(exec)
    .await?;
    Ok(log)
}

/// 位置最近 10 条迁入/迁出记录（按时间倒序）。
pub async fn list_location_history<'e, E>(
    exec: E,
    location_id: i64,
) -> Result<Vec<LocationHistoryEntry>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query(
        "SELECT l.id AS log_id, l.sample_id, s.sample_code, \
                l.from_location_id, l.to_location_id, \
                l.action, l.operator_name, l.note, l.created_at \
         FROM status_logs l \
         JOIN samples s ON s.id = l.sample_id \
         WHERE l.from_location_id = ? OR l.to_location_id = ? \
         ORDER BY l.id DESC \
         LIMIT 10",
    )
    .bind(location_id)
    .bind(location_id)
    .fetch_all(exec)
    .await?;

    let entries = rows
        .iter()
        .map(|r| {
            let from: Option<i64> = r.get("from_location_id");
            let to: Option<i64> = r.get("to_location_id");
            let (direction, other) = if to == Some(location_id) && from != Some(location_id) {
                ("move_in", from)
            } else {
                ("move_out", to)
            };
            LocationHistoryEntry {
                log_id: r.get("log_id"),
                sample_id: r.get("sample_id"),
                sample_code: r.get("sample_code"),
                direction: direction.to_string(),
                other_location_id: other,
                action: r.get("action"),
                operator_name: r.get("operator_name"),
                note: r.get("note"),
                created_at: r.get("created_at"),
            }
        })
        .collect();
    Ok(entries)
}

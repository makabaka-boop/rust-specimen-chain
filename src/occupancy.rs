//! 位置占用校验。
//! 规则：同一个位置（area/freezer_code/shelf_code/slot_code 唯一）同一时刻
//! 只能存放一个未归档样本；样本归档后位置被释放。

use crate::error::AppError;
use serde_json::json;
use sqlx::{Executor, Row, Sqlite, SqliteConnection};

/// 位置是否存在。
pub async fn location_exists<'e, E>(exec: E, location_id: i64) -> Result<bool, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query("SELECT 1 AS one FROM locations WHERE id = ?")
        .bind(location_id)
        .fetch_optional(exec)
        .await?;
    Ok(row.is_some())
}

/// 查找当前占用该位置的未归档样本（可排除某个样本自身）。
/// 返回 (sample_id, sample_code)。
pub async fn find_occupant<'e, E>(
    exec: E,
    location_id: i64,
    exclude_sample_id: Option<i64>,
) -> Result<Option<(i64, String)>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = match exclude_sample_id {
        Some(exclude) => sqlx::query(
            "SELECT id, sample_code FROM samples \
             WHERE location_id = ? AND current_status != 'archived' AND id != ?",
        )
        .bind(location_id)
        .bind(exclude)
        .fetch_optional(exec)
        .await?,
        None => sqlx::query(
            "SELECT id, sample_code FROM samples \
             WHERE location_id = ? AND current_status != 'archived'",
        )
        .bind(location_id)
        .fetch_optional(exec)
        .await?,
    };
    Ok(row.map(|r| (r.get::<i64, _>("id"), r.get::<String, _>("sample_code"))))
}

/// 校验位置可用：不存在 -> 404 LOCATION_NOT_FOUND；被占用 -> 409 LOCATION_OCCUPIED。
pub async fn ensure_location_available(
    conn: &mut SqliteConnection,
    location_id: i64,
    exclude_sample_id: Option<i64>,
) -> Result<(), AppError> {
    if !location_exists(&mut *conn, location_id).await? {
        return Err(AppError::not_found(
            "LOCATION_NOT_FOUND",
            format!("location {location_id} not found"),
        ));
    }
    if let Some((occupant_id, occupant_code)) =
        find_occupant(&mut *conn, location_id, exclude_sample_id).await?
    {
        return Err(AppError::conflict(
            "LOCATION_OCCUPIED",
            format!("location {location_id} is occupied by sample {occupant_code}"),
            json!({
                "location_id": location_id,
                "occupying_sample_id": occupant_id,
                "occupying_sample_code": occupant_code,
            }),
        ));
    }
    Ok(())
}

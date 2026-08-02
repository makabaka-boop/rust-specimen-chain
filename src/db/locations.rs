//! 存放位置表访问。

use crate::error::AppError;
use crate::models::Location;
use sqlx::{Executor, Sqlite};

pub async fn insert_location<'e, E>(
    exec: E,
    area: &str,
    freezer_code: &str,
    shelf_code: &str,
    slot_code: &str,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let res = sqlx::query(
        "INSERT INTO locations (area, freezer_code, shelf_code, slot_code) VALUES (?, ?, ?, ?)",
    )
    .bind(area)
    .bind(freezer_code)
    .bind(shelf_code)
    .bind(slot_code)
    .execute(exec)
    .await?;
    Ok(res.last_insert_rowid())
}

pub async fn find_location_by_id<'e, E>(exec: E, id: i64) -> Result<Option<Location>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let location = sqlx::query_as::<_, Location>("SELECT * FROM locations WHERE id = ?")
        .bind(id)
        .fetch_optional(exec)
        .await?;
    Ok(location)
}

pub async fn find_location_by_key<'e, E>(
    exec: E,
    area: &str,
    freezer_code: &str,
    shelf_code: &str,
    slot_code: &str,
) -> Result<Option<Location>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let location = sqlx::query_as::<_, Location>(
        "SELECT * FROM locations \
         WHERE area = ? AND freezer_code = ? AND shelf_code = ? AND slot_code = ?",
    )
    .bind(area)
    .bind(freezer_code)
    .bind(shelf_code)
    .bind(slot_code)
    .fetch_optional(exec)
    .await?;
    Ok(location)
}

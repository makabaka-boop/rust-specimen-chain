//! 样本表访问。

use crate::error::AppError;
use crate::models::Sample;
use sqlx::{Executor, Sqlite};

#[allow(clippy::too_many_arguments)]
pub async fn insert_sample<'e, E>(
    exec: E,
    sample_code: &str,
    batch_id: i64,
    sample_type: &str,
    current_status: &str,
    location_id: Option<i64>,
    now: &str,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let res = sqlx::query(
        "INSERT INTO samples \
         (sample_code, batch_id, sample_type, current_status, location_id, last_handled_at, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(sample_code)
    .bind(batch_id)
    .bind(sample_type)
    .bind(current_status)
    .bind(location_id)
    .bind(now)
    .bind(now)
    .execute(exec)
    .await?;
    Ok(res.last_insert_rowid())
}

pub async fn find_sample_by_id<'e, E>(exec: E, id: i64) -> Result<Option<Sample>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let sample = sqlx::query_as::<_, Sample>("SELECT * FROM samples WHERE id = ?")
        .bind(id)
        .fetch_optional(exec)
        .await?;
    Ok(sample)
}

pub async fn find_sample_by_code<'e, E>(
    exec: E,
    sample_code: &str,
) -> Result<Option<Sample>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let sample = sqlx::query_as::<_, Sample>("SELECT * FROM samples WHERE sample_code = ?")
        .bind(sample_code)
        .fetch_optional(exec)
        .await?;
    Ok(sample)
}

pub async fn list_samples_by_batch<'e, E>(exec: E, batch_id: i64) -> Result<Vec<Sample>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let samples =
        sqlx::query_as::<_, Sample>("SELECT * FROM samples WHERE batch_id = ? ORDER BY id")
            .bind(batch_id)
            .fetch_all(exec)
            .await?;
    Ok(samples)
}

pub async fn list_samples_by_status<'e, E>(
    exec: E,
    status: Option<&str>,
) -> Result<Vec<Sample>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let samples = match status {
        Some(status) => {
            sqlx::query_as::<_, Sample>(
                "SELECT * FROM samples WHERE current_status = ? ORDER BY id",
            )
            .bind(status)
            .fetch_all(exec)
            .await?
        }
        None => sqlx::query_as::<_, Sample>("SELECT * FROM samples ORDER BY id")
            .fetch_all(exec)
            .await?,
    };
    Ok(samples)
}

/// 位置当前存放的未归档样本。
pub async fn find_current_sample_at_location<'e, E>(
    exec: E,
    location_id: i64,
) -> Result<Option<Sample>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let sample = sqlx::query_as::<_, Sample>(
        "SELECT * FROM samples WHERE location_id = ? AND current_status != 'archived'",
    )
    .bind(location_id)
    .fetch_optional(exec)
    .await?;
    Ok(sample)
}

/// 更新状态（可同时变更位置：归档时传 None 释放位置）。
pub async fn update_status_and_location<'e, E>(
    exec: E,
    id: i64,
    current_status: &str,
    location_id: Option<i64>,
    now: &str,
) -> Result<(), AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    sqlx::query(
        "UPDATE samples SET current_status = ?, location_id = ?, last_handled_at = ? WHERE id = ?",
    )
    .bind(current_status)
    .bind(location_id)
    .bind(now)
    .bind(id)
    .execute(exec)
    .await?;
    Ok(())
}

/// 仅更新位置（位置变更）。
pub async fn update_location<'e, E>(
    exec: E,
    id: i64,
    location_id: i64,
    now: &str,
) -> Result<(), AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    sqlx::query("UPDATE samples SET location_id = ?, last_handled_at = ? WHERE id = ?")
        .bind(location_id)
        .bind(now)
        .bind(id)
        .execute(exec)
        .await?;
    Ok(())
}

//! 批次表访问。

use crate::error::AppError;
use crate::models::Batch;
use sqlx::{Executor, Sqlite};

pub async fn insert_batch<'e, E>(
    exec: E,
    batch_code: &str,
    project_name: &str,
    owner_name: &str,
    remark: Option<&str>,
    created_at: &str,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let res = sqlx::query(
        "INSERT INTO batches (batch_code, project_name, owner_name, remark, created_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(batch_code)
    .bind(project_name)
    .bind(owner_name)
    .bind(remark)
    .bind(created_at)
    .execute(exec)
    .await?;
    Ok(res.last_insert_rowid())
}

pub async fn find_batch_by_id<'e, E>(exec: E, id: i64) -> Result<Option<Batch>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let batch = sqlx::query_as::<_, Batch>("SELECT * FROM batches WHERE id = ?")
        .bind(id)
        .fetch_optional(exec)
        .await?;
    Ok(batch)
}

pub async fn find_batch_by_code<'e, E>(exec: E, batch_code: &str) -> Result<Option<Batch>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let batch = sqlx::query_as::<_, Batch>("SELECT * FROM batches WHERE batch_code = ?")
        .bind(batch_code)
        .fetch_optional(exec)
        .await?;
    Ok(batch)
}

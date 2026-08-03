//! 异常标记表访问 + 批次异常统计查询。

use crate::error::AppError;
use crate::models::{BatchIssueDetail, IssueFlag};
use sqlx::{Executor, Row, Sqlite};

pub async fn insert_issue<'e, E>(
    exec: E,
    sample_id: i64,
    issue_type: &str,
    description: Option<&str>,
    created_at: &str,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let res = sqlx::query(
        "INSERT INTO issue_flags (sample_id, issue_type, description, active, created_at) \
         VALUES (?, ?, ?, 1, ?)",
    )
    .bind(sample_id)
    .bind(issue_type)
    .bind(description)
    .bind(created_at)
    .execute(exec)
    .await?;
    Ok(res.last_insert_rowid())
}

pub async fn find_issue_by_id<'e, E>(exec: E, id: i64) -> Result<Option<IssueFlag>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let issue = sqlx::query_as::<_, IssueFlag>("SELECT * FROM issue_flags WHERE id = ?")
        .bind(id)
        .fetch_optional(exec)
        .await?;
    Ok(issue)
}

/// 查找同一样本同一 issue_type 的 active 异常（用于重复 active 校验）。
pub async fn find_active_issue_by_type<'e, E>(
    exec: E,
    sample_id: i64,
    issue_type: &str,
) -> Result<Option<IssueFlag>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let issue = sqlx::query_as::<_, IssueFlag>(
        "SELECT * FROM issue_flags \
         WHERE sample_id = ? AND issue_type = ? AND active = 1 \
         ORDER BY id DESC LIMIT 1",
    )
    .bind(sample_id)
    .bind(issue_type)
    .fetch_optional(exec)
    .await?;
    Ok(issue)
}

/// 批次异常明细（含样本编号与当前样本状态，按时间倒序）。
pub async fn list_issue_details_for_batch<'e, E>(
    exec: E,
    batch_id: i64,
) -> Result<Vec<BatchIssueDetail>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let details = sqlx::query_as::<_, BatchIssueDetail>(
        "SELECT f.id AS id, f.sample_id AS sample_id, s.sample_code AS sample_code, \
                f.issue_type AS issue_type, f.description AS description, f.active AS active, \
                f.created_at AS created_at, f.resolved_at AS resolved_at, \
                s.current_status AS sample_status \
         FROM issue_flags f \
         JOIN samples s ON s.id = f.sample_id \
         WHERE s.batch_id = ? \
         ORDER BY f.id DESC",
    )
    .bind(batch_id)
    .fetch_all(exec)
    .await?;
    Ok(details)
}

pub async fn mark_resolved<'e, E>(exec: E, id: i64, resolved_at: &str) -> Result<(), AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    sqlx::query("UPDATE issue_flags SET active = 0, resolved_at = ? WHERE id = ?")
        .bind(resolved_at)
        .bind(id)
        .execute(exec)
        .await?;
    Ok(())
}

/// 批次内存在 active 异常的样本数。
pub async fn count_samples_with_active_issues_in_batch<'e, E>(
    exec: E,
    batch_id: i64,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(
        "SELECT COUNT(DISTINCT f.sample_id) AS n \
         FROM issue_flags f \
         JOIN samples s ON s.id = f.sample_id \
         WHERE s.batch_id = ? AND f.active = 1",
    )
    .bind(batch_id)
    .fetch_one(exec)
    .await?;
    Ok(row.get::<i64, _>("n"))
}

/// 批次内异常标记总数（active=1 为未解除，active=0 为已解除）。
pub async fn count_issues_in_batch<'e, E>(
    exec: E,
    batch_id: i64,
    active: bool,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(
        "SELECT COUNT(*) AS n \
         FROM issue_flags f \
         JOIN samples s ON s.id = f.sample_id \
         WHERE s.batch_id = ? AND f.active = ?",
    )
    .bind(batch_id)
    .bind(active)
    .fetch_one(exec)
    .await?;
    Ok(row.get::<i64, _>("n"))
}

/// 批次内 active 异常按类型分组计数。
pub async fn active_issue_counts_by_type_in_batch<'e, E>(
    exec: E,
    batch_id: i64,
) -> Result<Vec<(String, i64)>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query(
        "SELECT f.issue_type AS issue_type, COUNT(*) AS n \
         FROM issue_flags f \
         JOIN samples s ON s.id = f.sample_id \
         WHERE s.batch_id = ? AND f.active = 1 \
         GROUP BY f.issue_type \
         ORDER BY f.issue_type",
    )
    .bind(batch_id)
    .fetch_all(exec)
    .await?;
    Ok(rows
        .iter()
        .map(|r| (r.get::<String, _>("issue_type"), r.get::<i64, _>("n")))
        .collect())
}

/// 批次内被异常阻断归档的样本数：
/// 已流转到 transferred（下一步即归档）且存在 active 异常的样本。
pub async fn count_archival_blocked_samples_in_batch<'e, E>(
    exec: E,
    batch_id: i64,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(
        "SELECT COUNT(DISTINCT s.id) AS n \
         FROM samples s \
         JOIN issue_flags f ON f.sample_id = s.id AND f.active = 1 \
         WHERE s.batch_id = ? AND s.current_status = 'transferred'",
    )
    .bind(batch_id)
    .fetch_one(exec)
    .await?;
    Ok(row.get::<i64, _>("n"))
}

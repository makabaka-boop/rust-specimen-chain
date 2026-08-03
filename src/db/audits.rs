//! 审计事件表访问。

use crate::error::AppError;
use crate::models::AuditEvent;
use sqlx::{Executor, Sqlite};

#[allow(clippy::too_many_arguments)]
pub async fn insert_audit<'e, E>(
    exec: E,
    entity_type: &str,
    entity_id: i64,
    action: &str,
    operator_name: &str,
    old_value: Option<&str>,
    new_value: Option<&str>,
    reason: Option<&str>,
    created_at: &str,
) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let res = sqlx::query(
        "INSERT INTO audit_events \
         (entity_type, entity_id, action, operator_name, old_value, new_value, reason, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(entity_type)
    .bind(entity_id)
    .bind(action)
    .bind(operator_name)
    .bind(old_value)
    .bind(new_value)
    .bind(reason)
    .bind(created_at)
    .execute(exec)
    .await?;
    Ok(res.last_insert_rowid())
}

/// 按样本查询审计事件（entity_type = 'sample'），可选操作者过滤，按时间倒序。
pub async fn list_audits_for_sample<'e, E>(
    exec: E,
    sample_id: i64,
    operator_name: Option<&str>,
) -> Result<Vec<AuditEvent>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let events = match operator_name {
        Some(operator) => sqlx::query_as::<_, AuditEvent>(
            "SELECT * FROM audit_events \
             WHERE entity_type = 'sample' AND entity_id = ? AND operator_name = ? \
             ORDER BY id DESC",
        )
        .bind(sample_id)
        .bind(operator)
        .fetch_all(exec)
        .await?,
        None => sqlx::query_as::<_, AuditEvent>(
            "SELECT * FROM audit_events \
             WHERE entity_type = 'sample' AND entity_id = ? \
             ORDER BY id DESC",
        )
        .bind(sample_id)
        .fetch_all(exec)
        .await?,
    };
    Ok(events)
}

/// 按位置查询最近 10 条迁入/迁出审计事件
/// （entity_type = 'location'，action 为 move_in / move_out，按时间倒序）。
pub async fn list_move_audits_for_location<'e, E>(
    exec: E,
    location_id: i64,
) -> Result<Vec<AuditEvent>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let events = sqlx::query_as::<_, AuditEvent>(
        "SELECT * FROM audit_events \
         WHERE entity_type = 'location' AND entity_id = ? AND action IN ('move_in', 'move_out') \
         ORDER BY id DESC \
         LIMIT 10",
    )
    .bind(location_id)
    .fetch_all(exec)
    .await?;
    Ok(events)
}

//! 异常阻断：存在 active 异常标记的样本不允许进入 archived。

use crate::error::AppError;
use serde_json::json;
use sqlx::{Executor, Row, Sqlite, SqliteConnection};

/// 统计样本当前 active 异常标记数量。
pub async fn count_active_issues<'e, E>(exec: E, sample_id: i64) -> Result<i64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query("SELECT COUNT(*) AS n FROM issue_flags WHERE sample_id = ? AND active = 1")
        .bind(sample_id)
        .fetch_one(exec)
        .await?;
    Ok(row.get::<i64, _>("n"))
}

/// 归档前校验：有 active 异常标记 -> 409 ACTIVE_ISSUE_BLOCK。
pub async fn ensure_archival_allowed(
    conn: &mut SqliteConnection,
    sample_id: i64,
) -> Result<(), AppError> {
    let active = count_active_issues(&mut *conn, sample_id).await?;
    if active > 0 {
        return Err(AppError::conflict(
            "ACTIVE_ISSUE_BLOCK",
            format!("sample {sample_id} has {active} active issue flag(s) and cannot be archived"),
            json!({
                "sample_id": sample_id,
                "active_issues": active,
            }),
        ));
    }
    Ok(())
}

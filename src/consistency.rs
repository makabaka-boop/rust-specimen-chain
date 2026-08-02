//! 一致性自检：扫描历史数据、位置占用与审计链路是否漂移。
//! 每项检查返回名称、是否通过、问题数量与问题明细，供自检接口统一输出。

use crate::error::AppError;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Serialize)]
pub struct CheckResult {
    pub name: &'static str,
    pub description: &'static str,
    pub passed: bool,
    pub issue_count: usize,
    pub issues: Vec<Value>,
}

impl CheckResult {
    fn new(name: &'static str, description: &'static str, issues: Vec<Value>) -> Self {
        Self {
            name,
            description,
            passed: issues.is_empty(),
            issue_count: issues.len(),
            issues,
        }
    }
}

/// 执行全部一致性检查并汇总为统一 JSON。
pub async fn run_consistency_checks(pool: &SqlitePool) -> Result<Value, AppError> {
    let checks = vec![
        check_status_log_consistency(pool).await?,
        check_location_conflicts(pool).await?,
        check_active_issue_create_audits(pool).await?,
        check_archived_location_released(pool).await?,
        check_import_created_logs(pool).await?,
        check_location_change_audits(pool).await?,
    ];
    let total_issues: usize = checks.iter().map(|c| c.issue_count).sum();
    Ok(json!({
        "ok": total_issues == 0,
        "total_issues": total_issues,
        "checks": checks,
    }))
}

/// 1. 样本当前状态与最后一条状态日志的 to_status 一致（含日志缺失）。
async fn check_status_log_consistency(pool: &SqlitePool) -> Result<CheckResult, AppError> {
    let rows = sqlx::query(
        "SELECT s.id AS sample_id, s.sample_code AS sample_code, \
                s.current_status AS current_status, \
                (SELECT l.to_status FROM status_logs l WHERE l.sample_id = s.id \
                  ORDER BY l.id DESC LIMIT 1) AS last_log_status, \
                (SELECT l.id FROM status_logs l WHERE l.sample_id = s.id \
                  ORDER BY l.id DESC LIMIT 1) AS last_log_id \
         FROM samples s \
         WHERE NOT EXISTS (SELECT 1 FROM status_logs l WHERE l.sample_id = s.id) \
            OR s.current_status != (SELECT l.to_status FROM status_logs l WHERE l.sample_id = s.id \
                                     ORDER BY l.id DESC LIMIT 1) \
         ORDER BY s.id",
    )
    .fetch_all(pool)
    .await?;
    let issues = rows
        .iter()
        .map(|r| {
            json!({
                "sample_id": r.get::<i64, _>("sample_id"),
                "sample_code": r.get::<String, _>("sample_code"),
                "current_status": r.get::<String, _>("current_status"),
                "last_log_status": r.get::<Option<String>, _>("last_log_status"),
                "last_log_id": r.get::<Option<i64>, _>("last_log_id"),
            })
        })
        .collect();
    Ok(CheckResult::new(
        "status_log_consistency",
        "样本当前状态与最后一条状态日志一致",
        issues,
    ))
}

/// 2. 未归档样本不存在位置冲突（同一位置最多一个未归档样本）。
async fn check_location_conflicts(pool: &SqlitePool) -> Result<CheckResult, AppError> {
    let rows = sqlx::query(
        "SELECT s.location_id AS location_id, COUNT(*) AS sample_count, \
                GROUP_CONCAT(s.sample_code, ',') AS sample_codes \
         FROM samples s \
         WHERE s.location_id IS NOT NULL AND s.current_status != 'archived' \
         GROUP BY s.location_id \
         HAVING COUNT(*) > 1 \
         ORDER BY s.location_id",
    )
    .fetch_all(pool)
    .await?;
    let issues = rows
        .iter()
        .map(|r| {
            let concatenated = r.get::<String, _>("sample_codes");
            let codes: Vec<String> = concatenated
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            json!({
                "location_id": r.get::<i64, _>("location_id"),
                "sample_count": r.get::<i64, _>("sample_count"),
                "sample_codes": codes,
            })
        })
        .collect();
    Ok(CheckResult::new(
        "location_conflict",
        "同一位置同一时刻最多一个未归档样本",
        issues,
    ))
}

/// 3. active 异常标记必须有对应的 issue_created 审计事件。
async fn check_active_issue_create_audits(pool: &SqlitePool) -> Result<CheckResult, AppError> {
    let rows = sqlx::query(
        "SELECT f.id AS issue_id, f.sample_id AS sample_id, s.sample_code AS sample_code, \
                f.issue_type AS issue_type, f.created_at AS created_at \
         FROM issue_flags f \
         JOIN samples s ON s.id = f.sample_id \
         WHERE f.active = 1 \
           AND NOT EXISTS ( \
               SELECT 1 FROM audit_events a \
               WHERE a.entity_type = 'sample' AND a.entity_id = f.sample_id \
                 AND a.action = 'issue_created' \
                 AND json_extract(a.new_value, '$.issue_id') = f.id \
           ) \
         ORDER BY f.id",
    )
    .fetch_all(pool)
    .await?;
    let issues = rows
        .iter()
        .map(|r| {
            json!({
                "issue_id": r.get::<i64, _>("issue_id"),
                "sample_id": r.get::<i64, _>("sample_id"),
                "sample_code": r.get::<String, _>("sample_code"),
                "issue_type": r.get::<String, _>("issue_type"),
                "created_at": r.get::<String, _>("created_at"),
            })
        })
        .collect();
    Ok(CheckResult::new(
        "active_issue_missing_audit",
        "active 异常标记存在创建审计事件",
        issues,
    ))
}

/// 4. 已归档样本不得仍占用位置（location_id 必须为空）。
async fn check_archived_location_released(pool: &SqlitePool) -> Result<CheckResult, AppError> {
    let rows = sqlx::query(
        "SELECT id AS sample_id, sample_code AS sample_code, location_id AS location_id \
         FROM samples \
         WHERE current_status = 'archived' AND location_id IS NOT NULL \
         ORDER BY id",
    )
    .fetch_all(pool)
    .await?;
    let issues = rows
        .iter()
        .map(|r| {
            json!({
                "sample_id": r.get::<i64, _>("sample_id"),
                "sample_code": r.get::<String, _>("sample_code"),
                "location_id": r.get::<i64, _>("location_id"),
            })
        })
        .collect();
    Ok(CheckResult::new(
        "archived_still_occupying",
        "已归档样本已释放位置",
        issues,
    ))
}

/// 5. 批量导入成功的样本必须有 created 状态日志。
async fn check_import_created_logs(pool: &SqlitePool) -> Result<CheckResult, AppError> {
    let rows = sqlx::query(
        "SELECT s.id AS sample_id, s.sample_code AS sample_code \
         FROM samples s \
         WHERE EXISTS ( \
               SELECT 1 FROM audit_events a \
               WHERE a.entity_type = 'sample' AND a.entity_id = s.id AND a.action = 'created' \
                 AND json_extract(a.new_value, '$.source') = 'import' \
           ) \
           AND NOT EXISTS ( \
               SELECT 1 FROM status_logs l \
               WHERE l.sample_id = s.id AND l.action = 'created' \
           ) \
         ORDER BY s.id",
    )
    .fetch_all(pool)
    .await?;
    let issues = rows
        .iter()
        .map(|r| {
            json!({
                "sample_id": r.get::<i64, _>("sample_id"),
                "sample_code": r.get::<String, _>("sample_code"),
            })
        })
        .collect();
    Ok(CheckResult::new(
        "import_missing_created_log",
        "批量导入成功的样本存在 created 状态日志",
        issues,
    ))
}

/// 6. 位置迁移必须有对应审计事件（按样本核对 location_change 日志数与审计数）。
async fn check_location_change_audits(pool: &SqlitePool) -> Result<CheckResult, AppError> {
    let rows = sqlx::query(
        "SELECT sample_id, sample_code, log_count, audit_count FROM ( \
             SELECT s.id AS sample_id, s.sample_code AS sample_code, \
                 (SELECT COUNT(*) FROM status_logs l \
                   WHERE l.sample_id = s.id AND l.action = 'location_change') AS log_count, \
                 (SELECT COUNT(*) FROM audit_events a \
                   WHERE a.entity_type = 'sample' AND a.entity_id = s.id \
                     AND a.action = 'location_change') AS audit_count \
             FROM samples s \
         ) \
         WHERE log_count != audit_count \
         ORDER BY sample_id",
    )
    .fetch_all(pool)
    .await?;
    let issues = rows
        .iter()
        .map(|r| {
            json!({
                "sample_id": r.get::<i64, _>("sample_id"),
                "sample_code": r.get::<String, _>("sample_code"),
                "location_change_log_count": r.get::<i64, _>("log_count"),
                "location_change_audit_count": r.get::<i64, _>("audit_count"),
            })
        })
        .collect();
    Ok(CheckResult::new(
        "location_change_missing_audit",
        "位置迁移存在对应审计事件",
        issues,
    ))
}

use sqlx::{SqlitePool, Sqlite, Transaction};
use serde_json::json;

use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::state_machine;

pub async fn create_batch(pool: &SqlitePool, req: &CreateBatchRequest) -> AppResult<Batch> {
    validate_non_empty("batch_code", &req.batch_code)?;
    validate_non_empty("project_name", &req.project_name)?;
    validate_non_empty("owner_name", &req.owner_name)?;

    let now = now_iso();
    let result = sqlx::query(
        r#"INSERT INTO batches (batch_code, project_name, owner_name, created_at, remark)
           VALUES (?, ?, ?, ?, ?)"#,
    )
    .bind(&req.batch_code)
    .bind(&req.project_name)
    .bind(&req.owner_name)
    .bind(&now)
    .bind(&req.remark)
    .execute(pool)
    .await
    .map_err(unique_to_conflict("batch_code", "批次编号已存在"))?;

    let id = result.last_insert_rowid();
    write_audit(
        pool,
        "batch",
        &id.to_string(),
        "create",
        &req.owner_name,
        None,
        Some(&serde_json::to_string(&json!({
            "batch_code": req.batch_code,
            "project_name": req.project_name,
            "owner_name": req.owner_name,
            "remark": req.remark,
        }))?),
        None,
    )
    .await?;

    get_batch_by_id(pool, id).await
}

pub async fn get_batch_by_id(pool: &SqlitePool, id: i64) -> AppResult<Batch> {
    sqlx::query_as::<_, Batch>("SELECT * FROM batches WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::not_found("batch_not_found", "批次不存在"))
}

pub async fn create_location(pool: &SqlitePool, req: &CreateLocationRequest) -> AppResult<Location> {
    validate_non_empty("area", &req.area)?;
    validate_non_empty("freezer_code", &req.freezer_code)?;
    validate_non_empty("shelf_code", &req.shelf_code)?;
    validate_non_empty("slot_code", &req.slot_code)?;

    let result = sqlx::query(
        r#"INSERT INTO locations (area, freezer_code, shelf_code, slot_code)
           VALUES (?, ?, ?, ?)"#,
    )
    .bind(&req.area)
    .bind(&req.freezer_code)
    .bind(&req.shelf_code)
    .bind(&req.slot_code)
    .execute(pool)
    .await
    .map_err(unique_to_conflict("location", "位置已存在"))?;

    let id = result.last_insert_rowid();
    get_location_by_id(pool, id).await
}

pub async fn get_location_by_id(pool: &SqlitePool, id: i64) -> AppResult<Location> {
    sqlx::query_as::<_, Location>("SELECT * FROM locations WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::not_found("location_not_found", "存放位置不存在"))
}

pub async fn ensure_location_exists(pool: &SqlitePool, id: i64) -> AppResult<()> {
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM locations WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    if exists.is_none() {
        return Err(AppError::bad_request("invalid_location", "存放位置不存在")
            .with_detail("location_id", json!(id)));
    }
    Ok(())
}

pub async fn get_sample_by_id(pool: &SqlitePool, id: i64) -> AppResult<Sample> {
    sqlx::query_as::<_, Sample>("SELECT * FROM samples WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::not_found("sample_not_found", "样本不存在"))
}

pub async fn get_sample_by_code(pool: &SqlitePool, code: &str) -> AppResult<Option<Sample>> {
    sqlx::query_as::<_, Sample>("SELECT * FROM samples WHERE sample_code = ?")
        .bind(code)
        .fetch_optional(pool)
        .await
        .map_err(Into::into)
}

pub async fn list_samples_by_batch(pool: &SqlitePool, batch_id: i64) -> AppResult<Vec<Sample>> {
    get_batch_by_id(pool, batch_id).await?;
    sqlx::query_as::<_, Sample>(
        "SELECT * FROM samples WHERE batch_id = ? ORDER BY id ASC",
    )
    .bind(batch_id)
    .fetch_all(pool)
    .await
    .map_err(Into::into)
}

pub async fn list_samples_by_status(pool: &SqlitePool, status: &str) -> AppResult<Vec<Sample>> {
    if !state_machine::is_valid_status(status) {
        return Err(AppError::bad_request("invalid_status", "非法的样本状态"));
    }
    sqlx::query_as::<_, Sample>(
        "SELECT * FROM samples WHERE current_status = ? ORDER BY id ASC",
    )
    .bind(status)
    .fetch_all(pool)
    .await
    .map_err(Into::into)
}

pub async fn get_current_sample_at_location(
    pool: &SqlitePool,
    location_id: i64,
) -> AppResult<Option<Sample>> {
    sqlx::query_as::<_, Sample>(
        r#"SELECT * FROM samples
           WHERE location_id = ? AND current_status != ?
           ORDER BY id DESC LIMIT 1"#,
    )
    .bind(location_id)
    .bind(state_machine::STATUS_ARCHIVED)
    .fetch_optional(pool)
    .await
    .map_err(Into::into)
}

pub async fn get_location_detail(
    pool: &SqlitePool,
    location_id: i64,
) -> AppResult<LocationDetailResponse> {
    let location = get_location_by_id(pool, location_id).await?;
    let current_sample = get_current_sample_at_location(pool, location_id).await?;

    let loc_str = location_id.to_string();
    let events = sqlx::query_as::<_, AuditEvent>(
        r#"SELECT * FROM audit_events
           WHERE action = 'change_location'
             AND (
               new_value LIKE ? OR new_value LIKE ?
               OR old_value LIKE ? OR old_value LIKE ?
             )
           ORDER BY id DESC LIMIT 50"#,
    )
    .bind(format!("%\"location_id\":{}}}", loc_str))
    .bind(format!("%\"location_id\":{},%", loc_str))
    .bind(format!("%\"location_id\":{}}}", loc_str))
    .bind(format!("%\"location_id\":{},%", loc_str))
    .fetch_all(pool)
    .await?;

    let mut recent_movements: Vec<LocationMovementEvent> = Vec::new();
    for ev in events {
        if recent_movements.len() >= 10 {
            break;
        }
        let sample_id = ev.entity_id.parse::<i64>().unwrap_or(0);
        let sample = get_sample_by_id(pool, sample_id).await?;
        let (from_loc, to_loc) = parse_locations_from_audit(&ev);
        let involves_target = from_loc == Some(location_id) || to_loc == Some(location_id);
        if !involves_target {
            continue;
        }
        recent_movements.push(LocationMovementEvent {
            audit_id: ev.id,
            sample_id,
            sample_code: sample.sample_code,
            from_location_id: from_loc,
            to_location_id: to_loc,
            operator_name: ev.operator_name,
            reason: ev.reason,
            created_at: ev.created_at,
        });
    }

    Ok(LocationDetailResponse {
        location,
        current_sample,
        recent_movements,
    })
}

fn parse_locations_from_audit(ev: &AuditEvent) -> (Option<i64>, Option<i64>) {
    let from_loc = ev
        .old_value
        .as_deref()
        .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok())
        .and_then(|v| v.get("location_id").cloned())
        .and_then(|v| v.as_i64());
    let to_loc = ev
        .new_value
        .as_deref()
        .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok())
        .and_then(|v| v.get("location_id").cloned())
        .and_then(|v| v.as_i64());
    (from_loc, to_loc)
}

pub async fn list_status_logs(pool: &SqlitePool, sample_id: i64) -> AppResult<Vec<StatusLog>> {
    get_sample_by_id(pool, sample_id).await?;
    sqlx::query_as::<_, StatusLog>(
        "SELECT * FROM status_logs WHERE sample_id = ? ORDER BY id ASC",
    )
    .bind(sample_id)
    .fetch_all(pool)
    .await
    .map_err(Into::into)
}

async fn get_last_status_log(
    pool: &SqlitePool,
    sample_id: i64,
) -> AppResult<Option<StatusLog>> {
    sqlx::query_as::<_, StatusLog>(
        "SELECT * FROM status_logs WHERE sample_id = ? ORDER BY id DESC LIMIT 1",
    )
    .bind(sample_id)
    .fetch_optional(pool)
    .await
    .map_err(Into::into)
}

async fn assert_status_log_consistent(
    pool: &SqlitePool,
    sample: &Sample,
) -> AppResult<()> {
    match get_last_status_log(pool, sample.id).await? {
        Some(last) if last.to_status == sample.current_status => Ok(()),
        Some(last) => Err(AppError::conflict(
            "status_log_inconsistent",
            "样本当前状态与最后一条状态日志不一致",
        )
        .with_detail("sample_id", json!(sample.id))
        .with_detail("current_status", json!(sample.current_status))
        .with_detail("last_log_to_status", json!(last.to_status))),
        None => Err(AppError::conflict(
            "status_log_inconsistent",
            "样本缺少状态日志，无法校验状态一致性",
        )
        .with_detail("sample_id", json!(sample.id))),
    }
}

pub async fn list_location_movements(
    pool: &SqlitePool,
    location_id: i64,
) -> AppResult<Vec<LocationMovementRecord>> {
    get_location_by_id(pool, location_id).await?;
    let from_pattern = format!("%|locmove:{}->%", location_id);
    let to_pattern = format!("%->{}|%", location_id);

    let logs = sqlx::query_as::<_, StatusLog>(
        r#"SELECT sl.* FROM status_logs sl
           JOIN samples s ON s.id = sl.sample_id
           WHERE sl.note LIKE ? OR sl.note LIKE ?
           ORDER BY sl.id DESC LIMIT 10"#,
    )
    .bind(&from_pattern)
    .bind(&to_pattern)
    .fetch_all(pool)
    .await?;

    let mut records = Vec::with_capacity(logs.len());
    for log in logs {
        let (from_loc, to_loc) = parse_location_movement(log.note.as_deref().unwrap_or(""), location_id);
        let sample = get_sample_by_id(pool, log.sample_id).await?;
        records.push(LocationMovementRecord {
            sample_id: log.sample_id,
            sample_code: sample.sample_code,
            from_location_id: from_loc,
            to_location_id: to_loc,
            action: log.action,
            operator_name: log.operator_name,
            note: strip_location_marker(log.note.as_deref().unwrap_or("")),
            created_at: log.created_at,
        });
    }
    Ok(records)
}

fn parse_location_marker(note: &str) -> Option<(Option<i64>, Option<i64>)> {
    let marker = "|locmove:";
    let pos = note.find(marker)?;
    let rest = &note[pos + marker.len()..];
    let end = rest.find('|').unwrap_or(rest.len());
    let payload = &rest[..end];
    let mut parts = payload.split("->");
    let from = parts
        .next()
        .and_then(|v| if v == "null" { None } else { v.parse::<i64>().ok() });
    let to = parts
        .next()
        .and_then(|v| if v == "null" { None } else { v.parse::<i64>().ok() });
    Some((from, to))
}

fn parse_location_movement(note: &str, target_location: i64) -> (Option<i64>, Option<i64>) {
    if let Some((from, to)) = parse_location_marker(note) {
        return (from, to);
    }
    (None, Some(target_location))
}

fn strip_location_marker(note: &str) -> Option<String> {
    if let Some(pos) = note.find("|locmove:") {
        let stripped = note[..pos].trim();
        if stripped.is_empty() {
            None
        } else {
            Some(stripped.to_string())
        }
    } else {
        let trimmed = note.trim();
        if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
    }
}

pub async fn create_anomaly(
    pool: &SqlitePool,
    sample_id: i64,
    req: &CreateAnomalyRequest,
) -> AppResult<AnomalyMark> {
    let sample = get_sample_by_id(pool, sample_id).await?;
    if sample.current_status == state_machine::STATUS_ARCHIVED {
        return Err(AppError::conflict(
            "archived_sample_locked",
            "已归档样本不能新增 active 异常标记",
        ));
    }
    validate_non_empty("issue_type", &req.issue_type)?;
    validate_non_empty("description", &req.description)?;
    validate_non_empty("operator_name", &req.operator_name)?;

    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM anomaly_marks WHERE sample_id = ? AND issue_type = ? AND active = 1 LIMIT 1",
    )
    .bind(sample_id)
    .bind(&req.issue_type)
    .fetch_optional(pool)
    .await?;
    if existing.is_some() {
        return Err(AppError::conflict(
            "duplicate_active_anomaly",
            "同一样本同一异常类型已存在未解除的异常标记",
        )
        .with_detail("sample_id", json!(sample_id))
        .with_detail("issue_type", json!(req.issue_type)));
    }

    let now = now_iso();
    let result = sqlx::query(
        r#"INSERT INTO anomaly_marks
           (sample_id, issue_type, description, active, created_at)
           VALUES (?, ?, ?, 1, ?)"#,
    )
    .bind(sample_id)
    .bind(&req.issue_type)
    .bind(&req.description)
    .bind(&now)
    .execute(pool)
    .await?;

    let id = result.last_insert_rowid();
    write_audit(
        pool,
        "sample",
        &sample_id.to_string(),
        "mark_anomaly",
        &req.operator_name,
        Some(&serde_json::to_string(&json!({
            "current_status": sample.current_status,
            "active_anomaly": false,
        }))?),
        Some(&serde_json::to_string(&json!({
            "current_status": sample.current_status,
            "active_anomaly": true,
            "issue_type": req.issue_type,
        }))?),
        Some(&req.description),
    )
    .await?;

    get_anomaly_by_id(pool, id).await
}

pub async fn resolve_anomaly(
    pool: &SqlitePool,
    anomaly_id: i64,
    req: &ResolveAnomalyRequest,
) -> AppResult<AnomalyMark> {
    let anomaly = get_anomaly_by_id(pool, anomaly_id).await?;
    if anomaly.active == 0 {
        return Err(AppError::conflict("anomaly_already_resolved", "异常已解除"));
    }
    validate_non_empty("operator_name", &req.operator_name)?;
    validate_non_empty("resolution_note", &req.resolution_note)?;

    let now = now_iso();
    sqlx::query(
        "UPDATE anomaly_marks SET active = 0, resolved_at = ? WHERE id = ?",
    )
    .bind(&now)
    .bind(anomaly_id)
    .execute(pool)
    .await?;

    write_audit(
        pool,
        "sample",
        &anomaly.sample_id.to_string(),
        "resolve_anomaly",
        &req.operator_name,
        Some(&serde_json::to_string(&json!({
            "active_anomaly": true,
            "issue_type": anomaly.issue_type,
            "description": anomaly.description,
        }))?),
        Some(&serde_json::to_string(&json!({
            "active_anomaly": false,
            "issue_type": anomaly.issue_type,
            "description": anomaly.description,
            "resolution_note": req.resolution_note,
        }))?),
        Some(&req.resolution_note),
    )
    .await?;

    get_anomaly_by_id(pool, anomaly_id).await
}

pub async fn get_anomaly_by_id(pool: &SqlitePool, id: i64) -> AppResult<AnomalyMark> {
    sqlx::query_as::<_, AnomalyMark>("SELECT * FROM anomaly_marks WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::not_found("anomaly_not_found", "异常标记不存在"))
}

pub async fn has_active_anomaly(pool: &SqlitePool, sample_id: i64) -> AppResult<bool> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM anomaly_marks WHERE sample_id = ? AND active = 1",
    )
    .bind(sample_id)
    .fetch_one(pool)
    .await?;
    Ok(count > 0)
}

pub async fn list_audit_events(
    pool: &SqlitePool,
    sample_id: Option<i64>,
    operator_name: Option<&str>,
) -> AppResult<Vec<AuditEvent>> {
    let mut sql = String::from("SELECT * FROM audit_events WHERE 1=1");
    let mut conditions: Vec<String> = Vec::new();

    if sample_id.is_some() {
        conditions.push("entity_id = ?".to_string());
    }
    if operator_name.is_some() {
        conditions.push("operator_name = ?".to_string());
    }
    if !conditions.is_empty() {
        sql.push_str(" AND ");
        sql.push_str(&conditions.join(" AND "));
    }
    sql.push_str(" ORDER BY id DESC");

    let mut query = sqlx::query_as::<_, AuditEvent>(&sql);
    if let Some(sid) = sample_id {
        query = query.bind(sid.to_string());
    }
    if let Some(op) = operator_name {
        query = query.bind(op.to_string());
    }

    query.fetch_all(pool).await.map_err(Into::into)
}

pub async fn batch_anomaly_stats(
    pool: &SqlitePool,
    batch_id: i64,
) -> AppResult<BatchAnomalyStats> {
    let batch = get_batch_by_id(pool, batch_id).await?;

    let total_samples: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM samples WHERE batch_id = ?")
            .bind(batch_id)
            .fetch_one(pool)
            .await?;

    let resolved_anomalies: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM anomaly_marks am
           JOIN samples s ON s.id = am.sample_id
           WHERE s.batch_id = ? AND am.active = 0"#,
    )
    .bind(batch_id)
    .fetch_one(pool)
    .await?;

    let samples_with_active_anomaly: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(DISTINCT s.id) FROM samples s
           JOIN anomaly_marks am ON am.sample_id = s.id
           WHERE s.batch_id = ? AND am.active = 1"#,
    )
    .bind(batch_id)
    .fetch_one(pool)
    .await?;

    let rows: Vec<(String, i64)> = sqlx::query_as(
        r#"SELECT am.issue_type as issue_type, COUNT(*) as count
           FROM anomaly_marks am
           JOIN samples s ON s.id = am.sample_id
           WHERE s.batch_id = ? AND am.active = 1
           GROUP BY am.issue_type
           ORDER BY am.issue_type ASC"#,
    )
    .bind(batch_id)
    .fetch_all(pool)
    .await?;

    let active_anomalies_by_issue_type = rows
        .into_iter()
        .map(|(issue_type, count)| IssueTypeCount { issue_type, count })
        .collect();

    Ok(BatchAnomalyStats {
        batch_id,
        batch_code: batch.batch_code,
        total_samples,
        samples_with_active_anomaly,
        resolved_anomalies,
        archive_blocked_samples: samples_with_active_anomaly,
        active_anomalies_by_issue_type,
    })
}

pub async fn list_batch_anomalies(
    pool: &SqlitePool,
    batch_id: i64,
) -> AppResult<Vec<BatchAnomalyDetail>> {
    get_batch_by_id(pool, batch_id).await?;

    let rows = sqlx::query_as::<_, (i64, i64, String, String, String, i64, String, Option<String>, String)>(
        r#"SELECT am.id as anomaly_id,
                  s.id as sample_id,
                  s.sample_code as sample_code,
                  am.issue_type as issue_type,
                  am.description as description,
                  am.active as active,
                  am.created_at as created_at,
                  am.resolved_at as resolved_at,
                  s.current_status as current_status
           FROM anomaly_marks am
           JOIN samples s ON s.id = am.sample_id
           WHERE s.batch_id = ?
           ORDER BY am.id DESC"#,
    )
    .bind(batch_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(
            |(anomaly_id, sample_id, sample_code, issue_type, description, active, created_at, resolved_at, current_status)| {
                BatchAnomalyDetail {
                    anomaly_id,
                    sample_id,
                    sample_code,
                    issue_type,
                    description,
                    active: active != 0,
                    created_at,
                    resolved_at,
                    current_status,
                }
            },
        )
        .collect())
}

pub async fn run_consistency_checks(pool: &SqlitePool) -> AppResult<ConsistencyReport> {
    let mut checks: Vec<ConsistencyCheck> = Vec::new();

    checks.push(check_status_log_consistency(pool).await?);
    checks.push(check_location_conflicts(pool).await?);
    checks.push(check_anomaly_audit(pool).await?);
    checks.push(check_archived_occupies_location(pool).await?);
    checks.push(check_missing_created_log(pool).await?);
    checks.push(check_missing_location_change_audit(pool).await?);

    let total_issues: i64 = checks.iter().map(|c| c.issue_count).sum();
    let passed = checks.iter().all(|c| c.passed);

    Ok(ConsistencyReport {
        passed,
        total_issues,
        checks,
    })
}

async fn check_status_log_consistency(pool: &SqlitePool) -> AppResult<ConsistencyCheck> {
    let rows: Vec<(i64, String, String, Option<String>)> = sqlx::query_as(
        r#"SELECT s.id, s.sample_code, s.current_status,
                  (SELECT sl.to_status FROM status_logs sl
                   WHERE sl.sample_id = s.id ORDER BY sl.id DESC LIMIT 1) as last_log
           FROM samples s
           ORDER BY s.id ASC"#,
    )
    .fetch_all(pool)
    .await?;

    let mut issues = Vec::new();
    for (id, code, current, last_log) in rows {
        match last_log {
            Some(last) if last == current => {}
            Some(last) => issues.push(ConsistencyIssue {
                sample_id: Some(id),
                sample_code: Some(code),
                location_id: None,
                anomaly_id: None,
                description: format!(
                    "current_status '{}' 与最后一条状态日志 to_status '{}' 不一致",
                    current, last
                ),
            }),
            None => issues.push(ConsistencyIssue {
                sample_id: Some(id),
                sample_code: Some(code),
                location_id: None,
                anomaly_id: None,
                description: "样本缺少任何状态日志".to_string(),
            }),
        }
    }
    Ok(build_check("status_log_consistency", issues))
}

async fn check_location_conflicts(pool: &SqlitePool) -> AppResult<ConsistencyCheck> {
    let rows: Vec<(i64, String, String, String, i64)> = sqlx::query_as(
        r#"SELECT l.id as loc_id, l.area, l.freezer_code, l.shelf_code, COUNT(*) as cnt
           FROM samples s
           JOIN locations l ON l.id = s.location_id
           WHERE s.current_status != 'archived' AND s.location_id IS NOT NULL
           GROUP BY l.id, l.area, l.freezer_code, l.shelf_code
           HAVING cnt > 1
           ORDER BY l.id ASC"#,
    )
    .fetch_all(pool)
    .await?;

    let mut issues = Vec::new();
    for (loc_id, area, f, shelf, cnt) in rows {
        issues.push(ConsistencyIssue {
            sample_id: None,
            sample_code: None,
            location_id: Some(loc_id),
            anomaly_id: None,
            description: format!(
                "位置 {}/{}/{} 同时被 {} 个未归档样本占用",
                area, f, shelf, cnt
            ),
        });
    }
    Ok(build_check("location_conflicts", issues))
}

async fn check_anomaly_audit(pool: &SqlitePool) -> AppResult<ConsistencyCheck> {
    let rows: Vec<(i64, i64, String, String)> = sqlx::query_as(
        r#"SELECT am.id, am.sample_id, s.sample_code, am.issue_type
           FROM anomaly_marks am
           JOIN samples s ON s.id = am.sample_id
           WHERE am.active = 1
             AND NOT EXISTS (
               SELECT 1 FROM audit_events ae
               WHERE ae.entity_type = 'sample'
                 AND ae.entity_id = CAST(am.sample_id AS TEXT)
                 AND ae.action = 'mark_anomaly'
             )"#,
    )
    .fetch_all(pool)
    .await?;

    let mut issues = Vec::new();
    for (anomaly_id, sample_id, code, issue_type) in rows {
        issues.push(ConsistencyIssue {
            sample_id: Some(sample_id),
            sample_code: Some(code),
            location_id: None,
            anomaly_id: Some(anomaly_id),
            description: format!("active 异常(issue_type={})缺少 mark_anomaly 审计事件", issue_type),
        });
    }
    Ok(build_check("active_anomaly_missing_audit", issues))
}

async fn check_archived_occupies_location(pool: &SqlitePool) -> AppResult<ConsistencyCheck> {
    let rows: Vec<(i64, String, i64)> = sqlx::query_as(
        r#"SELECT s.id, s.sample_code, s.location_id
           FROM samples s
           WHERE s.current_status = 'archived' AND s.location_id IS NOT NULL
           ORDER BY s.id ASC"#,
    )
    .fetch_all(pool)
    .await?;

    let mut issues = Vec::new();
    for (id, code, loc_id) in rows {
        issues.push(ConsistencyIssue {
            sample_id: Some(id),
            sample_code: Some(code),
            location_id: Some(loc_id),
            anomaly_id: None,
            description: "已归档样本仍占用位置，归档时应释放 location_id".to_string(),
        });
    }
    Ok(build_check("archived_samples_release_location", issues))
}

async fn check_missing_created_log(pool: &SqlitePool) -> AppResult<ConsistencyCheck> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        r#"SELECT s.id, s.sample_code FROM samples s
           WHERE NOT EXISTS (
             SELECT 1 FROM status_logs sl
             WHERE sl.sample_id = s.id AND sl.action = 'created'
           )
           ORDER BY s.id ASC"#,
    )
    .fetch_all(pool)
    .await?;

    let mut issues = Vec::new();
    for (id, code) in rows {
        issues.push(ConsistencyIssue {
            sample_id: Some(id),
            sample_code: Some(code),
            location_id: None,
            anomaly_id: None,
            description: "样本登记/导入后缺少 action=created 状态日志".to_string(),
        });
    }
    Ok(build_check("missing_created_status_log", issues))
}

async fn check_missing_location_change_audit(pool: &SqlitePool) -> AppResult<ConsistencyCheck> {
    let rows: Vec<(i64, String, i64, i64)> = sqlx::query_as(
        r#"SELECT * FROM (
             SELECT s.id as id, s.sample_code as sample_code,
                    (SELECT COUNT(*) FROM status_logs sl
                     WHERE sl.sample_id = s.id AND sl.action = 'change_location') as log_count,
                    (SELECT COUNT(*) FROM audit_events ae
                     WHERE ae.entity_type = 'sample'
                       AND ae.entity_id = CAST(s.id AS TEXT)
                       AND ae.action = 'change_location') as audit_count
             FROM samples s
           )
           WHERE log_count > 0 AND audit_count < log_count
           ORDER BY id ASC"#,
    )
    .fetch_all(pool)
    .await?;

    let mut issues = Vec::new();
    for (id, code, log_count, _audit_count) in rows {
        issues.push(ConsistencyIssue {
            sample_id: Some(id),
            sample_code: Some(code),
            location_id: None,
            anomaly_id: None,
            description: format!(
                "存在 {} 条 change_location 状态日志，但对应的审计事件数量不足",
                log_count
            ),
        });
    }
    Ok(build_check("location_change_missing_audit", issues))
}

fn build_check(name: &str, issues: Vec<ConsistencyIssue>) -> ConsistencyCheck {
    let count = issues.len() as i64;
    ConsistencyCheck {
        check_name: name.to_string(),
        passed: count == 0,
        issue_count: count,
        issues,
    }
}

pub async fn register_sample(
    pool: &SqlitePool,
    req: &RegisterSampleRequest,
) -> AppResult<Sample> {
    validate_non_empty("sample_code", &req.sample_code)?;
    validate_non_empty("sample_type", &req.sample_type)?;
    validate_non_empty("operator_name", &req.operator_name)?;
    get_batch_by_id(pool, req.batch_id).await?;

    let initial_status = req
        .initial_status
        .clone()
        .unwrap_or_else(|| state_machine::STATUS_COLLECTED.to_string());
    state_machine::validate_initial_status(&initial_status)?;

    if let Some(loc_id) = req.location_id {
        ensure_location_exists(pool, loc_id).await?;
        if initial_status != state_machine::STATUS_COLLECTED {
            ensure_location_available(pool, loc_id, None).await?;
        }
    }

    if get_sample_by_code(pool, &req.sample_code).await?.is_some() {
        return Err(AppError::conflict("duplicate_sample_code", "样本编号已存在"));
    }

    let now = now_iso();
    let mut tx = pool.begin().await?;

    let result = sqlx::query(
        r#"INSERT INTO samples
           (sample_code, batch_id, sample_type, current_status, location_id, last_handled_at)
           VALUES (?, ?, ?, ?, ?, ?)"#,
    )
    .bind(&req.sample_code)
    .bind(req.batch_id)
    .bind(&req.sample_type)
    .bind(&initial_status)
    .bind(req.location_id)
    .bind(&now)
    .execute(&mut *tx)
    .await
    .map_err(unique_to_conflict("sample_code", "样本编号已存在"))?;

    let sample_id = result.last_insert_rowid();

    insert_status_log_tx(
        &mut tx,
        sample_id,
        None,
        &initial_status,
        "created",
        &req.operator_name,
        req.note.clone(),
        &now,
    )
    .await?;

    write_audit_tx(
        &mut tx,
        "sample",
        &sample_id.to_string(),
        "create",
        &req.operator_name,
        None,
        Some(&serde_json::to_string(&json!({
            "sample_code": req.sample_code,
            "batch_id": req.batch_id,
            "sample_type": req.sample_type,
            "initial_status": initial_status,
            "location_id": req.location_id,
        }))?),
        None,
        &now,
    )
    .await?;

    tx.commit().await?;
    get_sample_by_id(pool, sample_id).await
}

pub async fn import_samples(
    pool: &SqlitePool,
    req: &ImportSamplesRequest,
) -> AppResult<ImportSamplesResponse> {
    validate_non_empty("operator_name", &req.operator_name)?;
    get_batch_by_id(pool, req.batch_id).await?;

    if req.samples.is_empty() {
        return Err(AppError::bad_request(
            "empty_import",
            "导入样本列表不能为空",
        ));
    }

    let mut seen_codes = std::collections::HashSet::new();
    for (idx, item) in req.samples.iter().enumerate() {
        if item.sample_code.trim().is_empty() {
            return Err(AppError::bad_request(
                "empty_sample_code",
                "样本编号不能为空",
            )
            .with_detail("index", json!(idx)));
        }
        if item.sample_type.trim().is_empty() {
            return Err(AppError::bad_request(
                "empty_sample_type",
                "样本类型不能为空",
            )
            .with_detail("index", json!(idx))
            .with_detail("sample_code", json!(item.sample_code)));
        }
        if !seen_codes.insert(item.sample_code.clone()) {
            return Err(AppError::conflict(
                "duplicate_sample_code_in_batch",
                "导入批次内存在重复的样本编号",
            )
            .with_detail("sample_code", json!(item.sample_code)));
        }
        let initial_status = item
            .initial_status
            .clone()
            .unwrap_or_else(|| state_machine::STATUS_COLLECTED.to_string());
        if let Err(e) = state_machine::validate_initial_status(&initial_status) {
            return Err(e.with_detail("index", json!(idx))
                .with_detail("sample_code", json!(item.sample_code)));
        }
        if let Some(loc_id) = item.location_id {
            if sqlx::query_scalar::<_, i64>("SELECT id FROM locations WHERE id = ?")
                .bind(loc_id)
                .fetch_optional(pool)
                .await?
                .is_none()
            {
                return Err(AppError::bad_request("invalid_location", "存放位置不存在")
                    .with_detail("location_id", json!(loc_id))
                    .with_detail("sample_code", json!(item.sample_code)));
            }
        }
        if get_sample_by_code(pool, &item.sample_code).await?.is_some() {
            return Err(AppError::conflict("duplicate_sample_code", "样本编号已存在")
                .with_detail("sample_code", json!(item.sample_code)));
        }
    }

    let mut tx = pool.begin().await?;
    let mut sample_ids = Vec::with_capacity(req.samples.len());
    let now = now_iso();

    for item in &req.samples {
        let initial_status = item
            .initial_status
            .clone()
            .unwrap_or_else(|| state_machine::STATUS_COLLECTED.to_string());

        if let Some(loc_id) = item.location_id {
            ensure_location_available_tx(&mut tx, loc_id, None).await?;
        }

        let result = sqlx::query(
            r#"INSERT INTO samples
               (sample_code, batch_id, sample_type, current_status, location_id, last_handled_at)
               VALUES (?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&item.sample_code)
        .bind(req.batch_id)
        .bind(&item.sample_type)
        .bind(&initial_status)
        .bind(item.location_id)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(unique_to_conflict("sample_code", "样本编号已存在"))?;

        let sample_id = result.last_insert_rowid();
        sample_ids.push(sample_id);

        insert_status_log_tx(
            &mut tx,
            sample_id,
            None,
            &initial_status,
            "created",
            &req.operator_name,
            None,
            &now,
        )
        .await?;

        write_audit_tx(
            &mut tx,
            "sample",
            &sample_id.to_string(),
            "create",
            &req.operator_name,
            None,
            Some(&serde_json::to_string(&json!({
                "sample_code": item.sample_code,
                "batch_id": req.batch_id,
                "sample_type": item.sample_type,
                "initial_status": initial_status,
                "location_id": item.location_id,
            }))?),
            None,
            &now,
        )
        .await?;
    }

    tx.commit().await?;

    Ok(ImportSamplesResponse {
        imported_count: sample_ids.len(),
        sample_ids,
    })
}

pub async fn update_sample_status(
    pool: &SqlitePool,
    sample_id: i64,
    req: &UpdateStatusRequest,
) -> AppResult<Sample> {
    validate_non_empty("to_status", &req.to_status)?;
    validate_non_empty("action", &req.action)?;
    validate_non_empty("operator_name", &req.operator_name)?;

    let sample = get_sample_by_id(pool, sample_id).await?;
    assert_status_log_consistent(pool, &sample).await?;
    state_machine::validate_transition(&sample.current_status, &req.to_status)?;

    if req.to_status == state_machine::STATUS_ARCHIVED {
        if has_active_anomaly(pool, sample_id).await? {
            return Err(AppError::conflict(
                "active_anomaly_blocks_archive",
                "存在未解除异常的样本不能归档",
            ));
        }
    }

    let now = now_iso();
    let old_status = sample.current_status.clone();
    let old_location = sample.location_id;

    let mut tx = pool.begin().await?;

    let new_location: Option<i64> = if req.to_status == state_machine::STATUS_ARCHIVED {
        None
    } else {
        sample.location_id
    };

    sqlx::query(
        r#"UPDATE samples
           SET current_status = ?, location_id = ?, last_handled_at = ?
           WHERE id = ?"#,
    )
    .bind(&req.to_status)
    .bind(new_location)
    .bind(&now)
    .bind(sample_id)
    .execute(&mut *tx)
    .await?;

    let note_for_log = if req.to_status == state_machine::STATUS_ARCHIVED {
        build_location_move_note(req.note.as_deref(), old_location, None)
    } else {
        req.note.clone()
    };

    insert_status_log_tx(
        &mut tx,
        sample_id,
        Some(&old_status),
        &req.to_status,
        &req.action,
        &req.operator_name,
        note_for_log,
        &now,
    )
    .await?;

    write_audit_tx(
        &mut tx,
        "sample",
        &sample_id.to_string(),
        "update_status",
        &req.operator_name,
        Some(&serde_json::to_string(&json!({
            "current_status": old_status,
            "location_id": old_location,
        }))?),
        Some(&serde_json::to_string(&json!({
            "current_status": req.to_status,
            "location_id": new_location,
        }))?),
        req.reason.as_deref(),
        &now,
    )
    .await?;

    tx.commit().await?;
    get_sample_by_id(pool, sample_id).await
}

pub async fn change_sample_location(
    pool: &SqlitePool,
    sample_id: i64,
    req: &ChangeLocationRequest,
) -> AppResult<Sample> {
    validate_non_empty("operator_name", &req.operator_name)?;

    let sample = get_sample_by_id(pool, sample_id).await?;

    if sample.current_status == state_machine::STATUS_ARCHIVED {
        return Err(AppError::conflict(
            "archived_sample_locked",
            "已归档样本不能变更位置",
        ));
    }

    if let Some(loc_id) = req.location_id {
        ensure_location_exists(pool, loc_id).await?;
        ensure_location_available(pool, loc_id, Some(sample_id)).await?;
    }

    let now = now_iso();
    let old_location = sample.location_id;
    let new_location = req.location_id;

    let mut tx = pool.begin().await?;

    sqlx::query(
        "UPDATE samples SET location_id = ?, last_handled_at = ? WHERE id = ?",
    )
    .bind(new_location)
    .bind(&now)
    .bind(sample_id)
    .execute(&mut *tx)
    .await?;

    let note = build_location_move_note(req.note.as_deref(), old_location, new_location);

    insert_status_log_tx(
        &mut tx,
        sample_id,
        Some(&sample.current_status),
        &sample.current_status,
        "change_location",
        &req.operator_name,
        note,
        &now,
    )
    .await?;

    write_audit_tx(
        &mut tx,
        "sample",
        &sample_id.to_string(),
        "change_location",
        &req.operator_name,
        Some(&serde_json::to_string(&json!({
            "current_status": sample.current_status,
            "location_id": old_location,
        }))?),
        Some(&serde_json::to_string(&json!({
            "current_status": sample.current_status,
            "location_id": new_location,
        }))?),
        req.reason.as_deref(),
        &now,
    )
    .await?;

    tx.commit().await?;
    get_sample_by_id(pool, sample_id).await
}

async fn ensure_location_available(
    pool: &SqlitePool,
    location_id: i64,
    exclude_sample_id: Option<i64>,
) -> AppResult<()> {
    let mut query = String::from(
        "SELECT id FROM samples WHERE location_id = ? AND current_status != ?",
    );
    if exclude_sample_id.is_some() {
        query.push_str(" AND id != ?");
    }
    query.push_str(" LIMIT 1");

    let mut q = sqlx::query_scalar::<_, i64>(&query)
        .bind(location_id)
        .bind(state_machine::STATUS_ARCHIVED);
    if let Some(ex) = exclude_sample_id {
        q = q.bind(ex);
    }

    if let Some(occupant) = q.fetch_optional(pool).await? {
        return Err(AppError::conflict("location_occupied", "该位置已被未归档样本占用")
            .with_detail("location_id", json!(location_id))
            .with_detail("occupant_sample_id", json!(occupant)));
    }
    Ok(())
}

async fn ensure_location_available_tx(
    tx: &mut Transaction<'_, Sqlite>,
    location_id: i64,
    exclude_sample_id: Option<i64>,
) -> AppResult<()> {
    let mut query = String::from(
        "SELECT id FROM samples WHERE location_id = ? AND current_status != ?",
    );
    if exclude_sample_id.is_some() {
        query.push_str(" AND id != ?");
    }
    query.push_str(" LIMIT 1");

    let mut q = sqlx::query_scalar::<_, i64>(&query)
        .bind(location_id)
        .bind(state_machine::STATUS_ARCHIVED);
    if let Some(ex) = exclude_sample_id {
        q = q.bind(ex);
    }

    if let Some(occupant) = q.fetch_optional(&mut **tx).await? {
        return Err(AppError::conflict("location_occupied", "该位置已被未归档样本占用")
            .with_detail("location_id", json!(location_id))
            .with_detail("occupant_sample_id", json!(occupant)));
    }
    Ok(())
}

fn build_location_move_note(
    user_note: Option<&str>,
    from: Option<i64>,
    to: Option<i64>,
) -> Option<String> {
    let from_str = from.map(|v| v.to_string()).unwrap_or_else(|| "null".to_string());
    let to_str = to.map(|v| v.to_string()).unwrap_or_else(|| "null".to_string());
    let marker = format!("|locmove:{}->{}|", from_str, to_str);
    match user_note {
        Some(n) if !n.trim().is_empty() => Some(format!("{}{}", n.trim(), marker)),
        _ => Some(marker),
    }
}

async fn insert_status_log_tx(
    tx: &mut Transaction<'_, Sqlite>,
    sample_id: i64,
    from_status: Option<&str>,
    to_status: &str,
    action: &str,
    operator_name: &str,
    note: Option<String>,
    created_at: &str,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO status_logs
           (sample_id, from_status, to_status, action, operator_name, note, created_at)
           VALUES (?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(sample_id)
    .bind(from_status)
    .bind(to_status)
    .bind(action)
    .bind(operator_name)
    .bind(note)
    .bind(created_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn write_audit(
    pool: &SqlitePool,
    entity_type: &str,
    entity_id: &str,
    action: &str,
    operator_name: &str,
    old_value: Option<&str>,
    new_value: Option<&str>,
    reason: Option<&str>,
) -> AppResult<()> {
    let now = now_iso();
    sqlx::query(
        r#"INSERT INTO audit_events
           (entity_type, entity_id, action, operator_name, old_value, new_value, reason, created_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(entity_type)
    .bind(entity_id)
    .bind(action)
    .bind(operator_name)
    .bind(old_value)
    .bind(new_value)
    .bind(reason)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn write_audit_tx(
    tx: &mut Transaction<'_, Sqlite>,
    entity_type: &str,
    entity_id: &str,
    action: &str,
    operator_name: &str,
    old_value: Option<&str>,
    new_value: Option<&str>,
    reason: Option<&str>,
    created_at: &str,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO audit_events
           (entity_type, entity_id, action, operator_name, old_value, new_value, reason, created_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(entity_type)
    .bind(entity_id)
    .bind(action)
    .bind(operator_name)
    .bind(old_value)
    .bind(new_value)
    .bind(reason)
    .bind(created_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn validate_non_empty(field: &'static str, value: &str) -> AppResult<()> {
    if value.trim().is_empty() {
        return Err(AppError::bad_request(
            "empty_field",
            format!("字段 '{}' 不能为空", field),
        ));
    }
    Ok(())
}

fn unique_to_conflict(
    field: &'static str,
    message: &'static str,
) -> impl Fn(sqlx::Error) -> AppError {
    move |err: sqlx::Error| {
        if let sqlx::Error::Database(ref db) = err {
            if db.message().contains("UNIQUE constraint failed") {
                return AppError::conflict("duplicate_resource", message)
                    .with_detail("field", serde_json::Value::String(field.to_string()));
            }
        }
        AppError::from(err)
    }
}

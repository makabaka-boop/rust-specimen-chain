use super::models::*;
use crate::error::{AppError, AppResult};
use sqlx::{SqlitePool, SqliteExecutor};

#[derive(Clone)]
pub struct Repository {
    pool: SqlitePool,
}

impl Repository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn create_batch(&self, req: &CreateBatchRequest) -> AppResult<Batch> {
        let now = now_iso();
        let batch = sqlx::query_as::<_, Batch>(
            r#"INSERT INTO batches (batch_code, project_name, owner_name, created_at, remark)
               VALUES (?, ?, ?, ?, ?)
               RETURNING id, batch_code, project_name, owner_name, created_at, remark"#,
        )
        .bind(&req.batch_code)
        .bind(&req.project_name)
        .bind(&req.owner_name)
        .bind(&now)
        .bind(&req.remark)
        .fetch_one(&self.pool)
        .await
        .map_err(map_unique_err("batch_code", req.batch_code.as_str()))?;
        Ok(batch)
    }

    pub async fn get_batch(&self, id: i64) -> AppResult<Batch> {
        let batch = sqlx::query_as::<_, Batch>(
            "SELECT id, batch_code, project_name, owner_name, created_at, remark FROM batches WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("batch {}", id)))?;
        Ok(batch)
    }

    pub async fn list_batches(&self) -> AppResult<Vec<Batch>> {
        let batches = sqlx::query_as::<_, Batch>(
            "SELECT id, batch_code, project_name, owner_name, created_at, remark FROM batches ORDER BY id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(batches)
    }

    pub async fn create_location(&self, req: &CreateLocationRequest) -> AppResult<Location> {
        let loc = sqlx::query_as::<_, Location>(
            r#"INSERT INTO locations (area, freezer_code, shelf_code, slot_code)
               VALUES (?, ?, ?, ?)
               RETURNING id, area, freezer_code, shelf_code, slot_code"#,
        )
        .bind(&req.area)
        .bind(&req.freezer_code)
        .bind(&req.shelf_code)
        .bind(&req.slot_code)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            if is_unique_violation(&e) {
                AppError::Conflict(format!(
                    "location {}/{}/{}/{} already exists",
                    req.area, req.freezer_code, req.shelf_code, req.slot_code
                ))
            } else {
                AppError::Database(e)
            }
        })?;
        Ok(loc)
    }

    pub async fn get_location(&self, id: i64) -> AppResult<Location> {
        let loc = sqlx::query_as::<_, Location>(
            "SELECT id, area, freezer_code, shelf_code, slot_code FROM locations WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("location {}", id)))?;
        Ok(loc)
    }

    pub async fn location_exists(&self, id: i64) -> AppResult<bool> {
        let exists: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM locations WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await?;
        Ok(exists.0 > 0)
    }

    pub async fn create_sample<'e, E>(
        executor: E,
        sample_code: &str,
        batch_id: i64,
        sample_type: &str,
        location_id: Option<i64>,
        initial_status: &str,
    ) -> AppResult<Sample>
    where
        E: SqliteExecutor<'e>,
    {
        let now = now_iso();
        let sample = sqlx::query_as::<_, Sample>(
            r#"INSERT INTO samples (sample_code, batch_id, sample_type, current_status, location_id, last_handled_at)
               VALUES (?, ?, ?, ?, ?, ?)
               RETURNING id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at"#,
        )
        .bind(sample_code)
        .bind(batch_id)
        .bind(sample_type)
        .bind(initial_status)
        .bind(location_id)
        .bind(&now)
        .fetch_one(executor)
        .await
        .map_err(|e| {
            if is_unique_violation(&e) {
                AppError::Conflict(format!("sample_code '{}' already exists", sample_code))
            } else {
                AppError::Database(e)
            }
        })?;
        Ok(sample)
    }

    pub async fn get_sample(&self, id: i64) -> AppResult<Sample> {
        let sample = sqlx::query_as::<_, Sample>(
            "SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at FROM samples WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("sample {}", id)))?;
        Ok(sample)
    }

    pub async fn sample_code_exists<'e, E>(executor: E, code: &str) -> AppResult<bool>
    where
        E: SqliteExecutor<'e>,
    {
        let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM samples WHERE sample_code = ?")
            .bind(code)
            .fetch_one(executor)
            .await?;
        Ok(row.0 > 0)
    }

    pub async fn update_sample_status(&self, id: i64, status: &str) -> AppResult<()> {
        let now = now_iso();
        let result = sqlx::query(
            "UPDATE samples SET current_status = ?, last_handled_at = ? WHERE id = ?",
        )
        .bind(status)
        .bind(&now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("sample {}", id)));
        }
        Ok(())
    }

    pub async fn update_sample_location<'e, E>(
        executor: E,
        sample_id: i64,
        location_id: Option<i64>,
    ) -> AppResult<()>
    where
        E: SqliteExecutor<'e>,
    {
        let now = now_iso();
        sqlx::query(
            "UPDATE samples SET location_id = ?, last_handled_at = ? WHERE id = ?",
        )
        .bind(location_id)
        .bind(&now)
        .bind(sample_id)
        .execute(executor)
        .await?;
        Ok(())
    }

    pub async fn count_non_archived_at_location<'e, E>(
        executor: E,
        location_id: i64,
        exclude_sample_id: Option<i64>,
    ) -> AppResult<i64>
    where
        E: SqliteExecutor<'e>,
    {
        let row: (i64,) = match exclude_sample_id {
            Some(ex_id) => sqlx::query_as(
                "SELECT COUNT(*) FROM samples WHERE location_id = ? AND current_status != 'archived' AND id != ?",
            )
            .bind(location_id)
            .bind(ex_id)
            .fetch_one(executor)
            .await?,
            None => sqlx::query_as(
                "SELECT COUNT(*) FROM samples WHERE location_id = ? AND current_status != 'archived'",
            )
            .bind(location_id)
            .fetch_one(executor)
            .await?,
        };
        Ok(row.0)
    }

    pub async fn insert_status_log<'e, E>(
        executor: E,
        sample_id: i64,
        from_status: Option<&str>,
        to_status: &str,
        action: &str,
        operator_name: &str,
        note: Option<&str>,
        location_id: Option<i64>,
    ) -> AppResult<i64>
    where
        E: SqliteExecutor<'e>,
    {
        let now = now_iso();
        let id: (i64,) = sqlx::query_as(
            r#"INSERT INTO status_logs (sample_id, from_status, to_status, action, operator_name, note, location_id, created_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?)
               RETURNING id"#,
        )
        .bind(sample_id)
        .bind(from_status)
        .bind(to_status)
        .bind(action)
        .bind(operator_name)
        .bind(note)
        .bind(location_id)
        .bind(&now)
        .fetch_one(executor)
        .await?;
        Ok(id.0)
    }

    pub async fn get_status_logs(&self, sample_id: i64) -> AppResult<Vec<StatusLog>> {
        let logs = sqlx::query_as::<_, StatusLog>(
            r#"SELECT id, sample_id, from_status, to_status, action, operator_name, note, location_id, created_at
               FROM status_logs WHERE sample_id = ? ORDER BY id ASC"#,
        )
        .bind(sample_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(logs)
    }

    pub async fn get_location_move_records(
        &self,
        location_id: i64,
        limit: i64,
    ) -> AppResult<Vec<LocationMoveRecord>> {
        let records = sqlx::query_as::<_, LocationMoveRecord>(
            r#"SELECT sl.id, sl.sample_id, s.sample_code, sl.action, sl.operator_name, sl.note, sl.created_at
               FROM status_logs sl
               JOIN samples s ON s.id = sl.sample_id
               WHERE sl.location_id = ?
               AND sl.action IN ('register', 'move_in', 'move_out', 'archive', 'change_location')
               ORDER BY sl.id DESC
               LIMIT ?"#,
        )
        .bind(location_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(records)
    }

    pub async fn create_anomaly(&self, req: &CreateAnomalyRequest) -> AppResult<Anomaly> {
        let now = now_iso();
        let anomaly = sqlx::query_as::<_, Anomaly>(
            r#"INSERT INTO anomalies (sample_id, issue_type, description, active, created_at)
               VALUES (?, ?, ?, 1, ?)
               RETURNING id, sample_id, issue_type, description, active, created_at, resolved_at"#,
        )
        .bind(req.sample_id)
        .bind(&req.issue_type)
        .bind(&req.description)
        .bind(&now)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            if is_unique_violation(&e) {
                AppError::Conflict(format!(
                    "sample {} already has an active anomaly of type '{}'",
                    req.sample_id, req.issue_type
                ))
            } else {
                AppError::Database(e)
            }
        })?;
        Ok(anomaly)
    }

    pub async fn resolve_anomaly(&self, id: i64) -> AppResult<Anomaly> {
        let now = now_iso();
        let anomaly = sqlx::query_as::<_, Anomaly>(
            r#"UPDATE anomalies SET active = 0, resolved_at = ?
               WHERE id = ? AND active = 1
               RETURNING id, sample_id, issue_type, description, active, created_at, resolved_at"#,
        )
        .bind(&now)
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("active anomaly {}", id)))?;
        Ok(anomaly)
    }

    pub async fn get_active_anomaly_count(&self, sample_id: i64) -> AppResult<i64> {
        let row: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM anomalies WHERE sample_id = ? AND active = 1")
                .bind(sample_id)
                .fetch_one(&self.pool)
                .await?;
        Ok(row.0)
    }

    pub async fn active_anomaly_exists_for_issue(
        &self,
        sample_id: i64,
        issue_type: &str,
    ) -> AppResult<bool> {
        let row: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM anomalies WHERE sample_id = ? AND issue_type = ? AND active = 1",
        )
        .bind(sample_id)
        .bind(issue_type)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.0 > 0)
    }

    pub async fn list_anomalies_for_sample(&self, sample_id: i64) -> AppResult<Vec<Anomaly>> {
        let anomalies = sqlx::query_as::<_, Anomaly>(
            r#"SELECT id, sample_id, issue_type, description, active, created_at, resolved_at
               FROM anomalies WHERE sample_id = ? ORDER BY id DESC"#,
        )
        .bind(sample_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(anomalies)
    }

    pub async fn insert_audit_event<'e, E>(
        executor: E,
        entity_type: &str,
        entity_id: i64,
        action: &str,
        operator_name: &str,
        old_value: Option<&str>,
        new_value: Option<&str>,
        reason: Option<&str>,
        location_id: Option<i64>,
    ) -> AppResult<()>
    where
        E: SqliteExecutor<'e>,
    {
        let now = now_iso();
        sqlx::query(
            r#"INSERT INTO audit_events (entity_type, entity_id, action, operator_name, old_value, new_value, reason, location_id, created_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(entity_type)
        .bind(entity_id)
        .bind(action)
        .bind(operator_name)
        .bind(old_value)
        .bind(new_value)
        .bind(reason)
        .bind(location_id)
        .bind(&now)
        .execute(executor)
        .await?;
        Ok(())
    }

    pub async fn get_last_status_log(&self, sample_id: i64) -> AppResult<Option<StatusLog>> {
        let log = sqlx::query_as::<_, StatusLog>(
            r#"SELECT id, sample_id, from_status, to_status, action, operator_name, note, location_id, created_at
               FROM status_logs WHERE sample_id = ? ORDER BY id DESC LIMIT 1"#,
        )
        .bind(sample_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(log)
    }

    pub async fn get_audit_events_by_location(
        &self,
        location_id: i64,
        limit: i64,
    ) -> AppResult<Vec<AuditEvent>> {
        let events = sqlx::query_as::<_, AuditEvent>(
            r#"SELECT id, entity_type, entity_id, action, operator_name, old_value, new_value, reason, location_id, created_at
               FROM audit_events
               WHERE location_id = ?
               AND action IN ('move_in', 'move_out', 'register', 'archive_release')
               ORDER BY id DESC
               LIMIT ?"#,
        )
        .bind(location_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(events)
    }

    pub async fn query_audit_events(
        &self,
        entity_type: Option<&str>,
        entity_id: Option<i64>,
        operator_name: Option<&str>,
    ) -> AppResult<Vec<AuditEvent>> {
        let events = sqlx::query_as::<_, AuditEvent>(
            r#"SELECT id, entity_type, entity_id, action, operator_name, old_value, new_value, reason, location_id, created_at
               FROM audit_events
               WHERE (?1 IS NULL OR entity_type = ?1)
               AND (?2 IS NULL OR entity_id = ?2)
               AND (?3 IS NULL OR operator_name = ?3)
               ORDER BY id DESC"#,
        )
        .bind(entity_type)
        .bind(entity_id)
        .bind(operator_name)
        .fetch_all(&self.pool)
        .await?;
        Ok(events)
    }

    pub async fn list_samples_by_batch(&self, batch_id: i64) -> AppResult<Vec<Sample>> {
        let samples = sqlx::query_as::<_, Sample>(
            r#"SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at
               FROM samples WHERE batch_id = ? ORDER BY id ASC"#,
        )
        .bind(batch_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(samples)
    }

    pub async fn list_samples_by_status(&self, status: &str) -> AppResult<Vec<Sample>> {
        let samples = sqlx::query_as::<_, Sample>(
            r#"SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at
               FROM samples WHERE current_status = ? ORDER BY id ASC"#,
        )
        .bind(status)
        .fetch_all(&self.pool)
        .await?;
        Ok(samples)
    }

    pub async fn get_sample_at_location(&self, location_id: i64) -> AppResult<Option<Sample>> {
        let sample = sqlx::query_as::<_, Sample>(
            r#"SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at
               FROM samples WHERE location_id = ? AND current_status != 'archived'
               LIMIT 1"#,
        )
        .bind(location_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(sample)
    }

    pub async fn get_batch_anomaly_stats(&self, batch_id: i64) -> AppResult<BatchAnomalyStats> {
        let batch = self.get_batch(batch_id).await?;
        let totals: (i64, i64, i64, i64, i64) = sqlx::query_as(
            r#"SELECT
               COUNT(DISTINCT s.id) as total_samples,
               COUNT(DISTINCT CASE WHEN a.active = 1 THEN s.id END) as anomalous_samples,
               COUNT(DISTINCT CASE WHEN a.active = 1 THEN a.id END) as active_anomalies,
               COUNT(DISTINCT CASE WHEN a.active = 0 THEN a.id END) as resolved_anomalies,
               COUNT(DISTINCT CASE WHEN a.active = 1 AND s.current_status = 'transferred' THEN s.id END) as archive_blocked_samples
               FROM samples s
               LEFT JOIN anomalies a ON a.sample_id = s.id
               WHERE s.batch_id = ?"#,
        )
        .bind(batch_id)
        .fetch_one(&self.pool)
        .await?;

        let rows: Vec<(String, i64)> = sqlx::query_as(
            r#"SELECT a.issue_type, COUNT(*) as cnt
               FROM anomalies a
               JOIN samples s ON s.id = a.sample_id
               WHERE s.batch_id = ? AND a.active = 1
               GROUP BY a.issue_type
               ORDER BY a.issue_type ASC"#,
        )
        .bind(batch_id)
        .fetch_all(&self.pool)
        .await?;

        let mut active_by_issue_type = std::collections::BTreeMap::new();
        for (issue_type, cnt) in rows {
            active_by_issue_type.insert(issue_type, cnt);
        }

        Ok(BatchAnomalyStats {
            batch_id: batch.id,
            batch_code: batch.batch_code,
            total_samples: totals.0,
            anomalous_samples: totals.1,
            active_anomalies: totals.2,
            resolved_anomalies: totals.3,
            archive_blocked_samples: totals.4,
            active_by_issue_type,
        })
    }

    pub async fn list_anomalies_by_batch(
        &self,
        batch_id: i64,
    ) -> AppResult<Vec<BatchAnomalyDetail>> {
        let _ = self.get_batch(batch_id).await?;
        let details = sqlx::query_as::<_, BatchAnomalyDetail>(
            r#"SELECT
               a.id as anomaly_id,
               a.sample_id,
               s.sample_code,
               a.issue_type,
               a.description,
               a.active,
               a.created_at,
               a.resolved_at,
               s.current_status
               FROM anomalies a
               JOIN samples s ON s.id = a.sample_id
               WHERE s.batch_id = ?
               ORDER BY a.id DESC"#,
        )
        .bind(batch_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(details)
    }

    pub async fn get_sample_with_relations(
        &self,
        sample: Sample,
    ) -> AppResult<SampleWithRelations> {
        let batch_code: Option<String> = sqlx::query_scalar(
            "SELECT batch_code FROM batches WHERE id = ?",
        )
        .bind(sample.batch_id)
        .fetch_optional(&self.pool)
        .await?
        .flatten();

        let location = if let Some(loc_id) = sample.location_id {
            sqlx::query_as::<_, Location>(
                "SELECT id, area, freezer_code, shelf_code, slot_code FROM locations WHERE id = ?",
            )
            .bind(loc_id)
            .fetch_optional(&self.pool)
            .await?
        } else {
            None
        };

        Ok(SampleWithRelations {
            sample,
            batch_code,
            location,
        })
    }

    pub async fn check_state_log_consistency(&self) -> AppResult<Vec<StateMismatchRow>> {
        let rows = sqlx::query_as::<_, StateMismatchRow>(
            r#"SELECT s.id as sample_id, s.sample_code, s.current_status,
                      (SELECT sl.to_status FROM status_logs sl WHERE sl.sample_id = s.id ORDER BY sl.id DESC LIMIT 1) as last_log_to_status
               FROM samples s
               WHERE EXISTS (SELECT 1 FROM status_logs sl2 WHERE sl2.sample_id = s.id)
               AND s.current_status != COALESCE(
                   (SELECT sl3.to_status FROM status_logs sl3 WHERE sl3.sample_id = s.id ORDER BY sl3.id DESC LIMIT 1),
                   ''
               )"#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn check_location_conflicts(&self) -> AppResult<Vec<LocationConflictRow>> {
        let rows = sqlx::query_as::<_, LocationConflictRow>(
            r#"SELECT l.id as location_id, l.area, l.freezer_code, l.shelf_code, l.slot_code,
                      COUNT(s.id) as sample_count
               FROM locations l
               JOIN samples s ON s.location_id = l.id AND s.current_status != 'archived'
               GROUP BY l.id
               HAVING COUNT(s.id) > 1"#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn check_active_anomalies_missing_audit(&self) -> AppResult<Vec<MissingAuditRow>> {
        let rows = sqlx::query_as::<_, MissingAuditRow>(
            r#"SELECT a.id as anomaly_id, a.sample_id, s.sample_code, a.issue_type
               FROM anomalies a
               JOIN samples s ON s.id = a.sample_id
               WHERE a.active = 1
               AND NOT EXISTS (
                   SELECT 1 FROM audit_events ae
                   WHERE ae.entity_type = 'anomaly'
                   AND ae.entity_id = a.id
                   AND ae.action = 'create'
               )"#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn check_archived_samples_occupying_location(&self) -> AppResult<Vec<ArchivedOccupyingRow>> {
        let rows = sqlx::query_as::<_, ArchivedOccupyingRow>(
            r#"SELECT s.id as sample_id, s.sample_code, s.location_id
               FROM samples s
               WHERE s.current_status = 'archived'
               AND s.location_id IS NOT NULL"#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn check_samples_missing_created_log(&self) -> AppResult<Vec<MissingCreatedLogRow>> {
        let rows = sqlx::query_as::<_, MissingCreatedLogRow>(
            r#"SELECT s.id as sample_id, s.sample_code
               FROM samples s
               WHERE NOT EXISTS (
                   SELECT 1 FROM status_logs sl
                   WHERE sl.sample_id = s.id
                   AND sl.action IN ('created', 'register')
               )"#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn check_location_moves_missing_audit(&self) -> AppResult<Vec<MissingMoveAuditRow>> {
        let rows = sqlx::query_as::<_, MissingMoveAuditRow>(
            r#"SELECT sl.sample_id, s.sample_code, sl.id as log_id, sl.action as log_action, sl.location_id
               FROM status_logs sl
               JOIN samples s ON s.id = sl.sample_id
               WHERE sl.action IN ('move_in', 'move_out')
               AND sl.location_id IS NOT NULL
               AND NOT EXISTS (
                   SELECT 1 FROM audit_events ae
                   WHERE ae.entity_type = 'sample'
                   AND ae.entity_id = sl.sample_id
                   AND ae.action = sl.action
                   AND ae.location_id = sl.location_id
               )"#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }
}

fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e.as_database_error().and_then(|d| d.code()), Some(code) if code == "2067" || code == "23000" || code == "1555")
}

fn map_unique_err(
    field: &'static str,
    value: &str,
) -> impl FnOnce(sqlx::Error) -> AppError {
    let v = value.to_string();
    move |e| {
        if is_unique_violation(&e) {
            AppError::Conflict(format!("{} '{}' already exists", field, v))
        } else {
            AppError::Database(e)
        }
    }
}

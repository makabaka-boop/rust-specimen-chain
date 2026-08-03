use crate::db::models::*;
use crate::db::Repository;
use crate::error::{AppError, AppResult};
use crate::state_machine::{self, STATUS_ARCHIVED, STATUS_COLLECTED};
use sqlx::SqlitePool;

#[derive(Clone)]
pub struct Services {
    pub repo: Repository,
}

impl Services {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            repo: Repository::new(pool),
        }
    }

    pub async fn create_batch(&self, req: &CreateBatchRequest) -> AppResult<Batch> {
        if req.batch_code.trim().is_empty() {
            return Err(AppError::Validation("batch_code is required".into()));
        }
        if req.project_name.trim().is_empty() {
            return Err(AppError::Validation("project_name is required".into()));
        }
        if req.owner_name.trim().is_empty() {
            return Err(AppError::Validation("owner_name is required".into()));
        }
        let batch = self.repo.create_batch(req).await?;
        Repository::insert_audit_event(
            self.repo.pool(),
            "batch",
            batch.id,
            "create",
            &req.owner_name,
            None,
            Some(&serde_json::to_string(&batch).unwrap_or_default()),
            None,
            None,
        )
        .await?;
        Ok(batch)
    }

    pub async fn list_batches(&self) -> AppResult<Vec<Batch>> {
        self.repo.list_batches().await
    }

    pub async fn get_batch(&self, id: i64) -> AppResult<Batch> {
        self.repo.get_batch(id).await
    }

    pub async fn create_location(&self, req: &CreateLocationRequest) -> AppResult<Location> {
        if req.area.trim().is_empty() {
            return Err(AppError::Validation("area is required".into()));
        }
        if req.freezer_code.trim().is_empty() {
            return Err(AppError::Validation("freezer_code is required".into()));
        }
        if req.shelf_code.trim().is_empty() {
            return Err(AppError::Validation("shelf_code is required".into()));
        }
        if req.slot_code.trim().is_empty() {
            return Err(AppError::Validation("slot_code is required".into()));
        }
        self.repo.create_location(req).await
    }

    pub async fn get_location(&self, id: i64) -> AppResult<Location> {
        self.repo.get_location(id).await
    }

    pub async fn register_sample(&self, req: &RegisterSampleRequest) -> AppResult<Sample> {
        if req.sample_code.trim().is_empty() {
            return Err(AppError::Validation("sample_code is required".into()));
        }
        if req.sample_type.trim().is_empty() {
            return Err(AppError::Validation("sample_type is required".into()));
        }
        if req.operator_name.trim().is_empty() {
            return Err(AppError::Validation("operator_name is required".into()));
        }

        let batch = self.repo.get_batch(req.batch_id).await?;
        let _ = batch;

        let mut tx = self.repo.pool().begin().await?;

        if let Some(loc_id) = req.location_id {
            let exists = Repository::location_exists_direct(&mut *tx, loc_id).await?;
            if !exists {
                return Err(AppError::Validation(format!(
                    "location {} does not exist",
                    loc_id
                )));
            }
            let count =
                Repository::count_non_archived_at_location(&mut *tx, loc_id, None).await?;
            if count > 0 {
                return Err(AppError::LocationOccupied(format!(
                    "location {} is already occupied",
                    loc_id
                )));
            }
        }

        let initial_status = STATUS_COLLECTED;
        let sample = Repository::create_sample(
            &mut *tx,
            &req.sample_code,
            req.batch_id,
            &req.sample_type,
            req.location_id,
            initial_status,
        )
        .await?;

        Repository::insert_status_log(
            &mut *tx,
            sample.id,
            None,
            initial_status,
            "register",
            &req.operator_name,
            Some("sample registered"),
            req.location_id,
        )
        .await?;

        let new_val = serde_json::to_string(&sample).unwrap_or_default();
        Repository::insert_audit_event(
            &mut *tx,
            "sample",
            sample.id,
            "create",
            &req.operator_name,
            None,
            Some(&new_val),
            None,
            req.location_id,
        )
        .await?;

        if let Some(loc_id) = req.location_id {
            let loc_info = serde_json::json!({
                "old_location_id": null,
                "new_location_id": loc_id,
            });
            Repository::insert_audit_event(
                &mut *tx,
                "sample",
                sample.id,
                "move_in",
                &req.operator_name,
                Some("null"),
                Some(&loc_info.to_string()),
                Some("sample registered at location"),
                Some(loc_id),
            )
            .await?;
        }

        tx.commit().await?;
        Ok(sample)
    }

    pub async fn bulk_import_samples(
        &self,
        req: &BulkImportRequest,
    ) -> AppResult<BulkImportResponse> {
        if req.samples.is_empty() {
            return Err(AppError::Validation("samples list cannot be empty".into()));
        }
        if req.operator_name.trim().is_empty() {
            return Err(AppError::Validation("operator_name is required".into()));
        }

        let mut tx = self.repo.pool().begin().await?;

        let batch_exists = Repository::batch_exists_direct(&mut *tx, req.batch_id).await?;
        if !batch_exists {
            return Err(AppError::Validation(format!(
                "batch {} does not exist",
                req.batch_id
            )));
        }

        let mut codes = std::collections::HashSet::new();
        for item in &req.samples {
            if item.sample_code.trim().is_empty() {
                return Err(AppError::Validation(
                    "sample_code cannot be empty".into(),
                ));
            }
            if item.sample_type.trim().is_empty() {
                return Err(AppError::Validation(format!(
                    "sample_type is empty for sample '{}'",
                    item.sample_code
                )));
            }
            if !codes.insert(&item.sample_code) {
                return Err(AppError::Conflict(format!(
                    "duplicate sample_code '{}' in bulk request",
                    item.sample_code
                )));
            }
        }

        let location_ids: Vec<i64> = req
            .samples
            .iter()
            .filter_map(|s| s.location_id)
            .collect();
        let mut location_counts: std::collections::HashMap<i64, i64> =
            std::collections::HashMap::new();
        for loc_id in &location_ids {
            let exists = Repository::location_exists_direct(&mut *tx, *loc_id).await?;
            if !exists {
                return Err(AppError::Validation(format!(
                    "location {} does not exist",
                    loc_id
                )));
            }
            *location_counts.entry(*loc_id).or_insert(0) += 1;
        }
        for (loc_id, count) in &location_counts {
            if *count > 1 {
                return Err(AppError::LocationOccupied(format!(
                    "location {} is assigned to multiple samples in this batch",
                    loc_id
                )));
            }
            let existing =
                Repository::count_non_archived_at_location(&mut *tx, *loc_id, None).await?;
            if existing > 0 {
                return Err(AppError::LocationOccupied(format!(
                    "location {} is already occupied",
                    loc_id
                )));
            }
        }

        for item in &req.samples {
            let exists = Repository::sample_code_exists(&mut *tx, &item.sample_code).await?;
            if exists {
                return Err(AppError::Conflict(format!(
                    "sample_code '{}' already exists",
                    item.sample_code
                )));
            }
        }

        let initial_status = STATUS_COLLECTED;
        let mut imported_ids = Vec::with_capacity(req.samples.len());
        for item in &req.samples {
            let sample = Repository::create_sample(
                &mut *tx,
                &item.sample_code,
                req.batch_id,
                &item.sample_type,
                item.location_id,
                initial_status,
            )
            .await?;

            Repository::insert_status_log(
                &mut *tx,
                sample.id,
                None,
                initial_status,
                "created",
                &req.operator_name,
                Some("bulk import"),
                item.location_id,
            )
            .await?;

            let new_val = serde_json::to_string(&sample).unwrap_or_default();
            Repository::insert_audit_event(
                &mut *tx,
                "sample",
                sample.id,
                "create",
                &req.operator_name,
                None,
                Some(&new_val),
                Some("bulk_import"),
                item.location_id,
            )
            .await?;

            if let Some(loc_id) = item.location_id {
                let loc_info = serde_json::json!({
                    "old_location_id": null,
                    "new_location_id": loc_id,
                });
                Repository::insert_audit_event(
                    &mut *tx,
                    "sample",
                    sample.id,
                    "move_in",
                    &req.operator_name,
                    Some("null"),
                    Some(&loc_info.to_string()),
                    Some("bulk import at location"),
                    Some(loc_id),
                )
                .await?;
            }

            imported_ids.push(sample.id);
        }

        tx.commit().await?;
        Ok(BulkImportResponse {
            imported_count: imported_ids.len(),
            sample_ids: imported_ids,
        })
    }

    pub async fn update_sample_status(
        &self,
        sample_id: i64,
        req: &UpdateStatusRequest,
    ) -> AppResult<Sample> {
        if req.operator_name.trim().is_empty() {
            return Err(AppError::Validation("operator_name is required".into()));
        }
        if req.action.trim().is_empty() {
            return Err(AppError::Validation("action is required".into()));
        }

        let sample = self.repo.get_sample(sample_id).await?;

        if let Some(last_log) = self.repo.get_last_status_log(sample_id).await? {
            if last_log.to_status != sample.current_status {
                return Err(AppError::StateInconsistent(format!(
                    "sample {} current_status '{}' does not match last status log to_status '{}' (log id {})",
                    sample_id, sample.current_status, last_log.to_status, last_log.id
                )));
            }
        }

        state_machine::validate_transition(&sample.current_status, &req.to_status)?;

        if req.to_status == STATUS_ARCHIVED {
            let active = self.repo.get_active_anomaly_count(sample_id).await?;
            if active > 0 {
                return Err(AppError::AnomalyBlocked(format!(
                    "sample {} has {} active anomal(ies), cannot archive",
                    sample_id, active
                )));
            }
        }

        let old_status = sample.current_status.clone();
        let old_value = serde_json::to_string(&sample).unwrap_or_default();
        let old_location_id = sample.location_id;

        self.repo
            .update_sample_status(sample_id, &req.to_status)
            .await?;

        if req.to_status == STATUS_ARCHIVED && old_location_id.is_some() {
            Repository::update_sample_location(self.repo.pool(), sample_id, None).await?;
        }

        Repository::insert_status_log(
            self.repo.pool(),
            sample_id,
            Some(&old_status),
            &req.to_status,
            &req.action,
            &req.operator_name,
            req.note.as_deref(),
            old_location_id,
        )
        .await?;

        let updated = self.repo.get_sample(sample_id).await?;
        let new_value = serde_json::to_string(&updated).unwrap_or_default();
        Repository::insert_audit_event(
            self.repo.pool(),
            "sample",
            sample_id,
            "update_status",
            &req.operator_name,
            Some(&old_value),
            Some(&new_value),
            req.note.as_deref(),
            old_location_id,
        )
        .await?;

        if req.to_status == STATUS_ARCHIVED {
            if let Some(loc_id) = old_location_id {
                let release_info = serde_json::json!({
                    "old_location_id": loc_id,
                    "new_location_id": null,
                    "released": true,
                });
                Repository::insert_audit_event(
                    self.repo.pool(),
                    "sample",
                    sample_id,
                    "archive_release",
                    &req.operator_name,
                    Some(&release_info.to_string()),
                    None,
                    Some("location released upon archiving"),
                    Some(loc_id),
                )
                .await?;
            }
        }

        Ok(updated)
    }

    pub async fn change_sample_location(
        &self,
        sample_id: i64,
        req: &ChangeLocationRequest,
    ) -> AppResult<Sample> {
        if req.operator_name.trim().is_empty() {
            return Err(AppError::Validation("operator_name is required".into()));
        }

        let sample = self.repo.get_sample(sample_id).await?;
        if sample.current_status == STATUS_ARCHIVED {
            return Err(AppError::ArchivedImmutable(
                "cannot change location of an archived sample".into(),
            ));
        }

        let old_location_id = sample.location_id;
        let old_value = serde_json::to_string(&sample).unwrap_or_default();

        let mut tx = self.repo.pool().begin().await?;

        if let Some(target_id) = req.target_location_id {
            let exists = Repository::location_exists_direct(&mut *tx, target_id).await?;
            if !exists {
                return Err(AppError::Validation(format!(
                    "location {} does not exist",
                    target_id
                )));
            }
            let count = Repository::count_non_archived_at_location(
                &mut *tx,
                target_id,
                Some(sample_id),
            )
            .await?;
            if count > 0 {
                return Err(AppError::LocationOccupied(format!(
                    "location {} is occupied by another non-archived sample",
                    target_id
                )));
            }
        }

        Repository::update_sample_location(&mut *tx, sample_id, req.target_location_id).await?;

        if let Some(old_loc) = old_location_id {
            Repository::insert_status_log(
                &mut *tx,
                sample_id,
                Some(&sample.current_status),
                &sample.current_status,
                "move_out",
                &req.operator_name,
                req.note.as_deref(),
                Some(old_loc),
            )
            .await?;
        }

        if let Some(new_loc) = req.target_location_id {
            Repository::insert_status_log(
                &mut *tx,
                sample_id,
                Some(&sample.current_status),
                &sample.current_status,
                "move_in",
                &req.operator_name,
                req.note.as_deref(),
                Some(new_loc),
            )
            .await?;
        } else if old_location_id.is_some() {
            Repository::insert_status_log(
                &mut *tx,
                sample_id,
                Some(&sample.current_status),
                &sample.current_status,
                "move_out",
                &req.operator_name,
                req.note.as_deref(),
                None,
            )
            .await?;
        }

        let updated = Repository::get_sample_direct(&mut *tx, sample_id).await?;
        let new_value = serde_json::to_string(&updated).unwrap_or_default();

        let loc_change_info = serde_json::json!({
            "old_location_id": old_location_id,
            "new_location_id": req.target_location_id,
        });

        if let Some(old_loc) = old_location_id {
            Repository::insert_audit_event(
                &mut *tx,
                "sample",
                sample_id,
                "move_out",
                &req.operator_name,
                Some(&loc_change_info.to_string()),
                None,
                req.note.as_deref(),
                Some(old_loc),
            )
            .await?;
        }

        if let Some(new_loc) = req.target_location_id {
            Repository::insert_audit_event(
                &mut *tx,
                "sample",
                sample_id,
                "move_in",
                &req.operator_name,
                None,
                Some(&loc_change_info.to_string()),
                req.note.as_deref(),
                Some(new_loc),
            )
            .await?;
        }

        Repository::insert_audit_event(
            &mut *tx,
            "sample",
            sample_id,
            "change_location",
            &req.operator_name,
            Some(&old_value),
            Some(&new_value),
            req.note.as_deref(),
            req.target_location_id,
        )
        .await?;

        tx.commit().await?;

        self.repo.get_sample(sample_id).await
    }

    pub async fn create_anomaly(&self, req: &CreateAnomalyRequest) -> AppResult<Anomaly> {
        if req.issue_type.trim().is_empty() {
            return Err(AppError::Validation("issue_type is required".into()));
        }
        if req.description.trim().is_empty() {
            return Err(AppError::Validation("description is required".into()));
        }
        if req.operator_name.trim().is_empty() {
            return Err(AppError::Validation("operator_name is required".into()));
        }

        let sample = self.repo.get_sample(req.sample_id).await?;
        if sample.current_status == STATUS_ARCHIVED {
            return Err(AppError::ArchivedImmutable(
                "cannot add active anomaly to an archived sample".into(),
            ));
        }

        let anomaly = self.repo.create_anomaly(req).await?;

        let new_val = serde_json::to_string(&anomaly).unwrap_or_default();
        Repository::insert_audit_event(
            self.repo.pool(),
            "anomaly",
            anomaly.id,
            "create",
            &req.operator_name,
            None,
            Some(&new_val),
            Some(&req.description),
            sample.location_id,
        )
        .await?;

        Ok(anomaly)
    }

    pub async fn resolve_anomaly(
        &self,
        anomaly_id: i64,
        req: &ResolveAnomalyRequest,
    ) -> AppResult<Anomaly> {
        if req.operator_name.trim().is_empty() {
            return Err(AppError::Validation("operator_name is required".into()));
        }
        let note = req.resolution_note.as_deref().unwrap_or("").trim();
        if note.is_empty() {
            return Err(AppError::Validation(
                "resolution_note is required when resolving an anomaly".into(),
            ));
        }

        let anomaly = self.repo.resolve_anomaly(anomaly_id).await?;
        let sample = self.repo.get_sample(anomaly.sample_id).await?;
        let new_val = serde_json::to_string(&anomaly).unwrap_or_default();
        Repository::insert_audit_event(
            self.repo.pool(),
            "anomaly",
            anomaly.id,
            "resolve",
            &req.operator_name,
            Some("active"),
            Some(&new_val),
            Some(note),
            sample.location_id,
        )
        .await?;
        Ok(anomaly)
    }

    pub async fn list_samples_by_batch(
        &self,
        batch_id: i64,
    ) -> AppResult<Vec<SampleWithRelations>> {
        let _ = self.repo.get_batch(batch_id).await?;
        let samples = self.repo.list_samples_by_batch(batch_id).await?;
        let mut result = Vec::with_capacity(samples.len());
        for s in samples {
            result.push(self.repo.get_sample_with_relations(s).await?);
        }
        Ok(result)
    }

    pub async fn list_samples_by_status(
        &self,
        status: &str,
    ) -> AppResult<Vec<SampleWithRelations>> {
        if !state_machine::is_valid_status(status) {
            return Err(AppError::Validation(format!(
                "invalid status '{}'. allowed: {:?}",
                status,
                state_machine::ALL_STATUSES
            )));
        }
        let samples = self.repo.list_samples_by_status(status).await?;
        let mut result = Vec::with_capacity(samples.len());
        for s in samples {
            result.push(self.repo.get_sample_with_relations(s).await?);
        }
        Ok(result)
    }

    pub async fn get_sample_at_location(
        &self,
        location_id: i64,
    ) -> AppResult<Option<SampleWithRelations>> {
        let _ = self.repo.get_location(location_id).await?;
        match self.repo.get_sample_at_location(location_id).await? {
            Some(s) => Ok(Some(self.repo.get_sample_with_relations(s).await?)),
            None => Ok(None),
        }
    }

    pub async fn get_location_detail(
        &self,
        location_id: i64,
    ) -> AppResult<LocationDetailResponse> {
        let location = self.repo.get_location(location_id).await?;
        let current_sample = match self.repo.get_sample_at_location(location_id).await? {
            Some(s) => Some(self.repo.get_sample_with_relations(s).await?),
            None => None,
        };
        let recent_move_audit_events = self
            .repo
            .get_audit_events_by_location(location_id, 10)
            .await?;
        Ok(LocationDetailResponse {
            location,
            current_sample,
            recent_move_audit_events,
        })
    }

    pub async fn get_sample_status_log(&self, sample_id: i64) -> AppResult<Vec<StatusLog>> {
        let _ = self.repo.get_sample(sample_id).await?;
        self.repo.get_status_logs(sample_id).await
    }

    pub async fn get_location_move_records(
        &self,
        location_id: i64,
    ) -> AppResult<Vec<LocationMoveRecord>> {
        let _ = self.repo.get_location(location_id).await?;
        self.repo.get_location_move_records(location_id, 10).await
    }

    pub async fn query_audit_events(
        &self,
        sample_id: Option<i64>,
        operator_name: Option<&str>,
    ) -> AppResult<Vec<AuditEvent>> {
        let entity_type = if sample_id.is_some() {
            Some("sample")
        } else {
            None
        };
        self.repo
            .query_audit_events(entity_type, sample_id, operator_name)
            .await
    }

    pub async fn get_batch_anomaly_stats(
        &self,
        batch_id: i64,
    ) -> AppResult<BatchAnomalyStats> {
        self.repo.get_batch_anomaly_stats(batch_id).await
    }

    pub async fn list_anomalies_by_batch(
        &self,
        batch_id: i64,
    ) -> AppResult<Vec<BatchAnomalyDetail>> {
        self.repo.list_anomalies_by_batch(batch_id).await
    }

    pub async fn get_sample(&self, id: i64) -> AppResult<SampleWithRelations> {
        let sample = self.repo.get_sample(id).await?;
        self.repo.get_sample_with_relations(sample).await
    }

    pub async fn run_consistency_checks(&self) -> AppResult<ConsistencyReport> {
        let mut checks: Vec<ConsistencyCheck> = Vec::new();
        let mut total_issues: i64 = 0;

        let state_mismatches = self.repo.check_state_log_consistency().await?;
        let state_issues: Vec<serde_json::Value> = state_mismatches
            .iter()
            .map(|r| {
                serde_json::json!({
                    "sample_id": r.sample_id,
                    "sample_code": r.sample_code,
                    "current_status": r.current_status,
                    "last_log_to_status": r.last_log_to_status,
                })
            })
            .collect();
        total_issues += state_issues.len() as i64;
        checks.push(ConsistencyCheck {
            check_name: "state_log_consistency".into(),
            description: "sample current_status matches last status_log to_status".into(),
            passed: state_issues.is_empty(),
            issue_count: state_issues.len() as i64,
            issues: state_issues,
        });

        let location_conflicts = self.repo.check_location_conflicts().await?;
        let loc_issues: Vec<serde_json::Value> = location_conflicts
            .iter()
            .map(|r| {
                serde_json::json!({
                    "location_id": r.location_id,
                    "area": r.area,
                    "freezer_code": r.freezer_code,
                    "shelf_code": r.shelf_code,
                    "slot_code": r.slot_code,
                    "sample_count": r.sample_count,
                })
            })
            .collect();
        total_issues += loc_issues.len() as i64;
        checks.push(ConsistencyCheck {
            check_name: "location_conflicts".into(),
            description: "no location holds more than one non-archived sample".into(),
            passed: loc_issues.is_empty(),
            issue_count: loc_issues.len() as i64,
            issues: loc_issues,
        });

        let missing_audits = self.repo.check_active_anomalies_missing_audit().await?;
        let audit_issues: Vec<serde_json::Value> = missing_audits
            .iter()
            .map(|r| {
                serde_json::json!({
                    "anomaly_id": r.anomaly_id,
                    "sample_id": r.sample_id,
                    "sample_code": r.sample_code,
                    "issue_type": r.issue_type,
                })
            })
            .collect();
        total_issues += audit_issues.len() as i64;
        checks.push(ConsistencyCheck {
            check_name: "active_anomaly_audit".into(),
            description: "every active anomaly has a create audit event".into(),
            passed: audit_issues.is_empty(),
            issue_count: audit_issues.len() as i64,
            issues: audit_issues,
        });

        let archived_occupying = self
            .repo
            .check_archived_samples_occupying_location()
            .await?;
        let arch_issues: Vec<serde_json::Value> = archived_occupying
            .iter()
            .map(|r| {
                serde_json::json!({
                    "sample_id": r.sample_id,
                    "sample_code": r.sample_code,
                    "location_id": r.location_id,
                })
            })
            .collect();
        total_issues += arch_issues.len() as i64;
        checks.push(ConsistencyCheck {
            check_name: "archived_location_release".into(),
            description: "archived samples have released their location (location_id is null)".into(),
            passed: arch_issues.is_empty(),
            issue_count: arch_issues.len() as i64,
            issues: arch_issues,
        });

        let missing_created = self.repo.check_samples_missing_created_log().await?;
        let created_issues: Vec<serde_json::Value> = missing_created
            .iter()
            .map(|r| {
                serde_json::json!({
                    "sample_id": r.sample_id,
                    "sample_code": r.sample_code,
                })
            })
            .collect();
        total_issues += created_issues.len() as i64;
        checks.push(ConsistencyCheck {
            check_name: "created_log_presence".into(),
            description: "every sample has a created or register status log".into(),
            passed: created_issues.is_empty(),
            issue_count: created_issues.len() as i64,
            issues: created_issues,
        });

        let missing_move_audits = self.repo.check_location_moves_missing_audit().await?;
        let move_issues: Vec<serde_json::Value> = missing_move_audits
            .iter()
            .map(|r| {
                serde_json::json!({
                    "sample_id": r.sample_id,
                    "sample_code": r.sample_code,
                    "status_log_id": r.log_id,
                    "action": r.log_action,
                    "location_id": r.location_id,
                })
            })
            .collect();
        total_issues += move_issues.len() as i64;
        checks.push(ConsistencyCheck {
            check_name: "location_move_audit".into(),
            description: "every move_in/move_out status log has a matching audit event".into(),
            passed: move_issues.is_empty(),
            issue_count: move_issues.len() as i64,
            issues: move_issues,
        });

        let failed_checks = checks.iter().filter(|c| !c.passed).count() as i64;
        let passed_checks = checks.len() as i64 - failed_checks;

        Ok(ConsistencyReport {
            checked_at: now_iso(),
            total_checks: checks.len() as i64,
            passed_checks,
            failed_checks,
            total_issues,
            checks,
        })
    }
}

impl Repository {
    async fn location_exists_direct<'e, E>(executor: E, id: i64) -> AppResult<bool>
    where
        E: sqlx::SqliteExecutor<'e>,
    {
        let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM locations WHERE id = ?")
            .bind(id)
            .fetch_one(executor)
            .await?;
        Ok(row.0 > 0)
    }

    async fn batch_exists_direct<'e, E>(executor: E, id: i64) -> AppResult<bool>
    where
        E: sqlx::SqliteExecutor<'e>,
    {
        let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM batches WHERE id = ?")
            .bind(id)
            .fetch_one(executor)
            .await?;
        Ok(row.0 > 0)
    }

    async fn get_sample_direct<'e, E>(executor: E, id: i64) -> AppResult<Sample>
    where
        E: sqlx::SqliteExecutor<'e>,
    {
        let sample = sqlx::query_as::<_, Sample>(
            "SELECT id, sample_code, batch_id, sample_type, current_status, location_id, last_handled_at FROM samples WHERE id = ?",
        )
        .bind(id)
        .fetch_one(executor)
        .await?;
        Ok(sample)
    }
}

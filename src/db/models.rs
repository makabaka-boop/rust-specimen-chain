use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Batch {
    pub id: i64,
    pub batch_code: String,
    pub project_name: String,
    pub owner_name: String,
    pub created_at: String,
    pub remark: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateBatchRequest {
    pub batch_code: String,
    pub project_name: String,
    pub owner_name: String,
    pub remark: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Location {
    pub id: i64,
    pub area: String,
    pub freezer_code: String,
    pub shelf_code: String,
    pub slot_code: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateLocationRequest {
    pub area: String,
    pub freezer_code: String,
    pub shelf_code: String,
    pub slot_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Sample {
    pub id: i64,
    pub sample_code: String,
    pub batch_id: i64,
    pub sample_type: String,
    pub current_status: String,
    pub location_id: Option<i64>,
    pub last_handled_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegisterSampleRequest {
    pub sample_code: String,
    pub batch_id: i64,
    pub sample_type: String,
    pub location_id: Option<i64>,
    pub operator_name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BulkImportSampleItem {
    pub sample_code: String,
    pub sample_type: String,
    pub location_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BulkImportRequest {
    pub batch_id: i64,
    pub operator_name: String,
    pub samples: Vec<BulkImportSampleItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BulkImportResponse {
    pub imported_count: usize,
    pub sample_ids: Vec<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateStatusRequest {
    pub to_status: String,
    pub action: String,
    pub operator_name: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChangeLocationRequest {
    pub target_location_id: Option<i64>,
    pub operator_name: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct StatusLog {
    pub id: i64,
    pub sample_id: i64,
    pub from_status: Option<String>,
    pub to_status: String,
    pub action: String,
    pub operator_name: String,
    pub note: Option<String>,
    pub location_id: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Anomaly {
    pub id: i64,
    pub sample_id: i64,
    pub issue_type: String,
    pub description: String,
    pub active: bool,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateAnomalyRequest {
    pub sample_id: i64,
    pub issue_type: String,
    pub description: String,
    pub operator_name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResolveAnomalyRequest {
    pub operator_name: String,
    pub resolution_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct AuditEvent {
    pub id: i64,
    pub entity_type: String,
    pub entity_id: i64,
    pub action: String,
    pub operator_name: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub reason: Option<String>,
    pub location_id: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SampleWithRelations {
    #[serde(flatten)]
    pub sample: Sample,
    pub batch_code: Option<String>,
    pub location: Option<Location>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchAnomalyStats {
    pub batch_id: i64,
    pub batch_code: String,
    pub total_samples: i64,
    pub anomalous_samples: i64,
    pub active_anomalies: i64,
    pub resolved_anomalies: i64,
    pub archive_blocked_samples: i64,
    pub active_by_issue_type: std::collections::BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct BatchAnomalyDetail {
    pub anomaly_id: i64,
    pub sample_id: i64,
    pub sample_code: String,
    pub issue_type: String,
    pub description: String,
    pub active: bool,
    pub created_at: String,
    pub resolved_at: Option<String>,
    pub current_status: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct LocationMoveRecord {
    pub id: i64,
    pub sample_id: i64,
    pub sample_code: String,
    pub action: String,
    pub operator_name: String,
    pub note: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocationDetailResponse {
    pub location: Location,
    pub current_sample: Option<SampleWithRelations>,
    pub recent_move_audit_events: Vec<AuditEvent>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConsistencyCheck {
    pub check_name: String,
    pub description: String,
    pub passed: bool,
    pub issue_count: i64,
    pub issues: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConsistencyReport {
    pub checked_at: String,
    pub total_checks: i64,
    pub passed_checks: i64,
    pub failed_checks: i64,
    pub total_issues: i64,
    pub checks: Vec<ConsistencyCheck>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct StateMismatchRow {
    pub sample_id: i64,
    pub sample_code: String,
    pub current_status: String,
    pub last_log_to_status: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LocationConflictRow {
    pub location_id: i64,
    pub area: String,
    pub freezer_code: String,
    pub shelf_code: String,
    pub slot_code: String,
    pub sample_count: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MissingAuditRow {
    pub anomaly_id: i64,
    pub sample_id: i64,
    pub sample_code: String,
    pub issue_type: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ArchivedOccupyingRow {
    pub sample_id: i64,
    pub sample_code: String,
    pub location_id: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MissingCreatedLogRow {
    pub sample_id: i64,
    pub sample_code: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MissingMoveAuditRow {
    pub sample_id: i64,
    pub sample_code: String,
    pub log_id: i64,
    pub log_action: String,
    pub location_id: Option<i64>,
}

pub fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

pub fn parse_dt(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

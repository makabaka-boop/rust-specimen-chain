use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Batch {
    pub id: i64,
    pub batch_code: String,
    pub project_name: String,
    pub owner_name: String,
    pub created_at: String,
    pub remark: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateBatchRequest {
    pub batch_code: String,
    pub project_name: String,
    pub owner_name: String,
    pub remark: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Location {
    pub id: i64,
    pub area: String,
    pub freezer_code: String,
    pub shelf_code: String,
    pub slot_code: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateLocationRequest {
    pub area: String,
    pub freezer_code: String,
    pub shelf_code: String,
    pub slot_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Sample {
    pub id: i64,
    pub sample_code: String,
    pub batch_id: i64,
    pub sample_type: String,
    pub current_status: String,
    pub location_id: Option<i64>,
    pub last_handled_at: String,
}

#[derive(Debug, Deserialize)]
pub struct RegisterSampleRequest {
    pub sample_code: String,
    pub batch_id: i64,
    pub sample_type: String,
    pub initial_status: Option<String>,
    pub location_id: Option<i64>,
    pub operator_name: String,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ImportSampleItem {
    pub sample_code: String,
    pub sample_type: String,
    pub initial_status: Option<String>,
    pub location_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct ImportSamplesRequest {
    pub batch_id: i64,
    pub operator_name: String,
    pub samples: Vec<ImportSampleItem>,
}

#[derive(Debug, Serialize)]
pub struct ImportSamplesResponse {
    pub imported_count: usize,
    pub sample_ids: Vec<i64>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateStatusRequest {
    pub to_status: String,
    pub action: String,
    pub operator_name: String,
    pub note: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChangeLocationRequest {
    pub location_id: Option<i64>,
    pub operator_name: String,
    pub note: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateAnomalyRequest {
    pub issue_type: String,
    pub description: String,
    pub operator_name: String,
}

#[derive(Debug, Deserialize)]
pub struct ResolveAnomalyRequest {
    pub operator_name: String,
    pub resolution_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct StatusLog {
    pub id: i64,
    pub sample_id: i64,
    pub from_status: Option<String>,
    pub to_status: String,
    pub action: String,
    pub operator_name: String,
    pub note: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AnomalyMark {
    pub id: i64,
    pub sample_id: i64,
    pub issue_type: String,
    pub description: String,
    pub active: i64,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AuditEvent {
    pub id: i64,
    pub entity_type: String,
    pub entity_id: String,
    pub action: String,
    pub operator_name: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub reason: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct LocationMovementRecord {
    pub sample_id: i64,
    pub sample_code: String,
    pub from_location_id: Option<i64>,
    pub to_location_id: Option<i64>,
    pub action: String,
    pub operator_name: String,
    pub note: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocationMovementEvent {
    pub audit_id: i64,
    pub sample_id: i64,
    pub sample_code: String,
    pub from_location_id: Option<i64>,
    pub to_location_id: Option<i64>,
    pub operator_name: String,
    pub reason: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct LocationDetailResponse {
    pub location: Location,
    pub current_sample: Option<Sample>,
    pub recent_movements: Vec<LocationMovementEvent>,
}

#[derive(Debug, Serialize)]
pub struct IssueTypeCount {
    pub issue_type: String,
    pub count: i64,
}

#[derive(Debug, Serialize)]
pub struct BatchAnomalyStats {
    pub batch_id: i64,
    pub batch_code: String,
    pub total_samples: i64,
    pub samples_with_active_anomaly: i64,
    pub resolved_anomalies: i64,
    pub archive_blocked_samples: i64,
    pub active_anomalies_by_issue_type: Vec<IssueTypeCount>,
}

#[derive(Debug, Serialize)]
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

#[derive(Debug, Serialize)]
pub struct ConsistencyIssue {
    pub sample_id: Option<i64>,
    pub sample_code: Option<String>,
    pub location_id: Option<i64>,
    pub anomaly_id: Option<i64>,
    pub description: String,
}

#[derive(Debug, Serialize)]
pub struct ConsistencyCheck {
    pub check_name: String,
    pub passed: bool,
    pub issue_count: i64,
    pub issues: Vec<ConsistencyIssue>,
}

#[derive(Debug, Serialize)]
pub struct ConsistencyReport {
    pub passed: bool,
    pub total_issues: i64,
    pub checks: Vec<ConsistencyCheck>,
}

pub fn now_iso() -> String {
    let now: DateTime<Utc> = Utc::now();
    now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

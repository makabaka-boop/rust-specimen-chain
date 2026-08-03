//! Domain entities (row structs) and request/response DTOs.
//!
//! All serialised fields use `snake_case`, matching both the API contract and
//! the database columns. Row structs derive `sqlx::FromRow` for query mapping.

use serde::{Deserialize, Serialize};
use sqlx::FromRow;

// --- Entity rows -------------------------------------------------------------

#[derive(Debug, Serialize, FromRow)]
pub struct Batch {
    pub id: i64,
    pub batch_code: String,
    pub project_name: String,
    pub owner_name: String,
    pub created_at: String,
    pub remark: Option<String>,
}

#[derive(Debug, Serialize, FromRow)]
pub struct Location {
    pub id: i64,
    pub area: String,
    pub freezer_code: String,
    pub shelf_code: String,
    pub slot_code: String,
    pub created_at: String,
}

#[derive(Debug, Serialize, FromRow)]
pub struct Sample {
    pub id: i64,
    pub sample_code: String,
    pub batch_id: i64,
    pub sample_type: String,
    pub current_status: String,
    pub location_id: Option<i64>,
    pub last_handled_at: String,
}

#[derive(Debug, Serialize, FromRow)]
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

#[derive(Debug, Serialize, FromRow)]
pub struct Issue {
    pub id: i64,
    pub sample_id: i64,
    pub issue_type: String,
    pub description: Option<String>,
    pub active: bool,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Serialize, FromRow)]
pub struct AuditEvent {
    pub id: i64,
    pub entity_type: String,
    pub entity_id: i64,
    pub action: String,
    pub operator_name: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub reason: Option<String>,
    pub created_at: String,
}

// --- Request DTOs ------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct CreateBatchRequest {
    pub batch_code: String,
    pub project_name: String,
    pub owner_name: String,
    pub remark: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateLocationRequest {
    pub area: String,
    pub freezer_code: String,
    pub shelf_code: String,
    pub slot_code: String,
}

#[derive(Debug, Deserialize)]
pub struct RegisterSampleRequest {
    pub sample_code: String,
    pub batch_id: i64,
    pub sample_type: String,
    /// Optional initial status; defaults to `collected`. Must be a valid
    /// initial status when supplied.
    pub initial_status: Option<String>,
    pub location_id: Option<i64>,
    pub operator_name: String,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BulkImportRequest {
    pub batch_id: i64,
    pub operator_name: String,
    pub samples: Vec<BulkImportItem>,
}

#[derive(Debug, Deserialize)]
pub struct BulkImportItem {
    pub sample_code: String,
    pub sample_type: String,
    pub initial_status: Option<String>,
    pub location_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateStatusRequest {
    pub to_status: String,
    pub operator_name: String,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MoveLocationRequest {
    pub location_id: Option<i64>,
    pub operator_name: String,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct FlagIssueRequest {
    pub issue_type: String,
    pub description: Option<String>,
    pub operator_name: String,
}

#[derive(Debug, Deserialize)]
pub struct ResolveIssueRequest {
    // Optional at the wire level so a missing field yields our fixed
    // VALIDATION_ERROR shape rather than axum's raw 422.
    pub operator_name: Option<String>,
    pub reason: Option<String>,
}

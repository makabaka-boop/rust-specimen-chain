//! 数据模型：数据库实体 + 请求/查询参数结构。
//! 序列化字段统一 snake_case（serde 默认即字段原名）。

use serde::{Deserialize, Serialize};
use sqlx::FromRow;

// ---------- 批次 ----------

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Batch {
    pub id: i64,
    pub batch_code: String,
    pub project_name: String,
    pub owner_name: String,
    pub remark: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateBatchRequest {
    pub batch_code: String,
    pub project_name: String,
    pub owner_name: String,
    pub remark: Option<String>,
    pub operator_name: Option<String>,
}

// ---------- 存放位置 ----------

#[derive(Debug, Clone, Serialize, FromRow)]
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
    pub operator_name: Option<String>,
}

// ---------- 样本 ----------

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Sample {
    pub id: i64,
    pub sample_code: String,
    pub batch_id: i64,
    pub sample_type: String,
    pub current_status: String,
    pub location_id: Option<i64>,
    pub last_handled_at: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
pub struct RegisterSampleRequest {
    pub sample_code: String,
    pub batch_id: i64,
    pub sample_type: String,
    pub location_id: Option<i64>,
    pub operator_name: String,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ImportSamplesRequest {
    pub batch_id: i64,
    pub operator_name: String,
    pub samples: Vec<ImportSampleItem>,
}

#[derive(Debug, Deserialize)]
pub struct ImportSampleItem {
    pub sample_code: String,
    pub sample_type: String,
    pub location_id: Option<i64>,
    pub initial_status: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateStatusRequest {
    pub to_status: String,
    pub operator_name: String,
    pub note: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChangeLocationRequest {
    pub location_id: i64,
    pub operator_name: String,
    pub note: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SampleListQuery {
    pub status: Option<String>,
}

// ---------- 状态日志 ----------

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct StatusLog {
    pub id: i64,
    pub sample_id: i64,
    pub from_status: Option<String>,
    pub to_status: String,
    pub action: String,
    pub operator_name: String,
    pub note: Option<String>,
    pub from_location_id: Option<i64>,
    pub to_location_id: Option<i64>,
    pub created_at: String,
}

/// 位置迁入/迁出记录（由状态日志推导）。
#[derive(Debug, Clone, Serialize)]
pub struct LocationHistoryEntry {
    pub log_id: i64,
    pub sample_id: i64,
    pub sample_code: String,
    /// move_in = 迁入该位置；move_out = 从该位置迁出
    pub direction: String,
    pub other_location_id: Option<i64>,
    pub action: String,
    pub operator_name: String,
    pub note: Option<String>,
    pub created_at: String,
}

// ---------- 异常标记 ----------

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct IssueFlag {
    pub id: i64,
    pub sample_id: i64,
    pub issue_type: String,
    pub description: Option<String>,
    pub active: bool,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateIssueRequest {
    pub issue_type: String,
    pub description: Option<String>,
    pub operator_name: String,
}

#[derive(Debug, Deserialize)]
pub struct ResolveIssueRequest {
    pub operator_name: String,
    pub reason: Option<String>,
}

/// 批次异常明细（按批次查询异常时返回，附带样本编号与当前样本状态）。
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BatchIssueDetail {
    pub id: i64,
    pub sample_id: i64,
    pub sample_code: String,
    pub issue_type: String,
    pub description: Option<String>,
    pub active: bool,
    pub created_at: String,
    pub resolved_at: Option<String>,
    pub sample_status: String,
}

// ---------- 审计事件 ----------

#[derive(Debug, Clone, Serialize, FromRow)]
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

#[derive(Debug, Deserialize)]
pub struct AuditListQuery {
    pub operator_name: Option<String>,
}

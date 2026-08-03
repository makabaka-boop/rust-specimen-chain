use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("validation error: {0}")]
    Validation(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("state transition invalid: {0}")]
    InvalidStateTransition(String),

    #[error("location occupied: {0}")]
    LocationOccupied(String),

    #[error("anomaly blocked: {0}")]
    AnomalyBlocked(String),

    #[error("state inconsistent: {0}")]
    StateInconsistent(String),

    #[error("archived sample immutable: {0}")]
    ArchivedImmutable(String),

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("internal error: {0}")]
    Internal(String),
}

impl AppError {
    pub fn error_code(&self) -> &'static str {
        match self {
            AppError::Validation(_) => "VALIDATION_ERROR",
            AppError::NotFound(_) => "NOT_FOUND",
            AppError::Conflict(_) => "CONFLICT",
            AppError::InvalidStateTransition(_) => "INVALID_STATE_TRANSITION",
            AppError::LocationOccupied(_) => "LOCATION_OCCUPIED",
            AppError::AnomalyBlocked(_) => "ANOMALY_BLOCKED",
            AppError::StateInconsistent(_) => "STATE_INCONSISTENT",
            AppError::ArchivedImmutable(_) => "ARCHIVED_IMMUTABLE",
            AppError::Database(_) => "DATABASE_ERROR",
            AppError::Internal(_) => "INTERNAL_ERROR",
        }
    }

    pub fn status_code(&self) -> StatusCode {
        match self {
            AppError::Validation(_) => StatusCode::BAD_REQUEST,
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::Conflict(_) => StatusCode::CONFLICT,
            AppError::InvalidStateTransition(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AppError::LocationOccupied(_) => StatusCode::CONFLICT,
            AppError::AnomalyBlocked(_) => StatusCode::LOCKED,
            AppError::StateInconsistent(_) => StatusCode::CONFLICT,
            AppError::ArchivedImmutable(_) => StatusCode::LOCKED,
            AppError::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn details(&self) -> Value {
        match self {
            AppError::Validation(field) => json!({ "field": field }),
            AppError::NotFound(resource) => json!({ "resource": resource }),
            AppError::Conflict(reason) => json!({ "reason": reason }),
            AppError::InvalidStateTransition(info) => json!({ "info": info }),
            AppError::LocationOccupied(info) => json!({ "info": info }),
            AppError::AnomalyBlocked(info) => json!({ "info": info }),
            AppError::StateInconsistent(info) => json!({ "info": info }),
            AppError::ArchivedImmutable(info) => json!({ "info": info }),
            _ => json!({}),
        }
    }
}

pub type AppResult<T> = Result<T, AppError>;

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body = json!({
            "error_code": self.error_code(),
            "message": self.to_string(),
            "details": self.details(),
        });
        (self.status_code(), Json(body)).into_response()
    }
}

pub fn validation_errors(details: &HashMap<String, String>) -> Value {
    let mut map = serde_json::Map::new();
    for (k, v) in details {
        map.insert(k.clone(), Value::String(v.clone()));
    }
    Value::Object(map)
}

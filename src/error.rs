//! Unified error type and its conversion into the fixed error response shape:
//!
//! ```json
//! {"error_code":"...","message":"...","details":{...}}
//! ```

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

/// Application error carrying an HTTP status, a stable machine-readable
/// `error_code`, a human message and optional structured `details`.
#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub error_code: String,
    pub message: String,
    pub details: Value,
}

impl AppError {
    pub fn new(
        status: StatusCode,
        error_code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        AppError {
            status,
            error_code: error_code.into(),
            message: message.into(),
            details: json!({}),
        }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }

    // --- Common constructors -------------------------------------------------

    pub fn validation(message: impl Into<String>) -> Self {
        AppError::new(StatusCode::BAD_REQUEST, "VALIDATION_ERROR", message)
    }

    pub fn not_found(entity: &str) -> Self {
        AppError::new(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            format!("{entity} not found"),
        )
    }

    pub fn conflict(error_code: impl Into<String>, message: impl Into<String>) -> Self {
        AppError::new(StatusCode::CONFLICT, error_code, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR", message)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.error_code, self.message)
    }
}

impl std::error::Error for AppError {}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        // Surface unique-constraint violations distinctly where possible; the
        // occupancy index and unique codes rely on this.
        if let sqlx::Error::Database(db_err) = &err {
            if db_err.is_unique_violation() {
                return AppError::conflict(
                    "UNIQUE_VIOLATION",
                    format!("unique constraint violated: {}", db_err.message()),
                );
            }
        }
        AppError::internal(format!("database error: {err}"))
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body = Json(json!({
            "error_code": self.error_code,
            "message": self.message,
            "details": self.details,
        }));
        (self.status, body).into_response()
    }
}

/// Convenience alias used throughout handlers.
pub type AppResult<T> = Result<T, AppError>;

//! 统一错误处理。
//! 所有错误响应固定为 {"error_code":"...","message":"...","details":{...}}。

use axum::{
    extract::{rejection::JsonRejection, FromRequest, Request},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub error_code: &'static str,
    pub message: String,
    pub details: Value,
}

impl AppError {
    pub fn new(
        status: StatusCode,
        error_code: &'static str,
        message: impl Into<String>,
        details: Value,
    ) -> Self {
        Self {
            status,
            error_code,
            message: message.into(),
            details,
        }
    }

    /// 400 参数校验失败
    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "VALIDATION_ERROR", message, json!({}))
    }

    /// 400 状态值非法（未知状态 / 非法初始状态）
    pub fn invalid_status(message: impl Into<String>, details: Value) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "INVALID_STATUS", message, details)
    }

    /// 404 资源不存在（error_code 由调用方指定，如 SAMPLE_NOT_FOUND）
    pub fn not_found(error_code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, error_code, message, json!({}))
    }

    /// 409 业务冲突（占用、重复、非法流转、异常阻断等）
    pub fn conflict(error_code: &'static str, message: impl Into<String>, details: Value) -> Self {
        Self::new(StatusCode::CONFLICT, error_code, message, details)
    }

    /// 500 内部错误
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            message,
            json!({}),
        )
    }

    /// 向 details 追加一个字段（链式）。
    pub fn with_detail(mut self, key: &str, value: Value) -> Self {
        if let Value::Object(ref mut map) = self.details {
            map.insert(key.to_string(), value);
        }
        self
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body = json!({
            "error_code": self.error_code,
            "message": self.message,
            "details": self.details,
        });
        (self.status, Json(body)).into_response()
    }
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        AppError::internal(format!("database error: {err}"))
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.error_code, self.message)
    }
}

impl std::error::Error for AppError {}

/// 自定义 JSON 提取器：请求体缺失或反序列化失败时，
/// 同样返回统一错误格式（400 VALIDATION_ERROR），而不是 axum 默认的纯文本。
pub struct ApiJson<T>(pub T);

#[axum::async_trait]
impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(ApiJson(value)),
            Err(rejection) => Err(json_rejection_to_error(rejection)),
        }
    }
}

fn json_rejection_to_error(rejection: JsonRejection) -> AppError {
    AppError::validation(format!("invalid request body: {rejection}"))
}

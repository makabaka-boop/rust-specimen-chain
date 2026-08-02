//! 通用输入校验辅助。

use crate::error::AppError;
use serde_json::json;

/// 必填字符串：去除首尾空白后为空则返回 400 VALIDATION_ERROR。
pub fn require_non_empty(value: &str, field: &str) -> Result<String, AppError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(AppError::validation(format!("{field} must not be empty"))
            .with_detail("field", json!(field)))
    } else {
        Ok(trimmed.to_string())
    }
}

/// 可选字符串：去除首尾空白，空串视为 None。
pub fn optional_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 业务必填的可选字符串（如位置变更原因）：缺失或空白返回 400 VALIDATION_ERROR。
pub fn require_optional_non_empty(value: Option<&str>, field: &str) -> Result<String, AppError> {
    optional_trimmed(value).ok_or_else(|| {
        AppError::validation(format!("{field} must not be empty")).with_detail("field", json!(field))
    })
}

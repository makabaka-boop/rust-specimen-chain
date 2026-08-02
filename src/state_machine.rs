//! 样本状态机。
//! 状态只允许 collected -> stored -> processing -> transferred -> archived，
//! 严格顺序流转，不能跳过关键状态，archived 为终态。

use crate::error::AppError;
use serde_json::json;

pub const COLLECTED: &str = "collected";
pub const STORED: &str = "stored";
pub const PROCESSING: &str = "processing";
pub const TRANSFERRED: &str = "transferred";
pub const ARCHIVED: &str = "archived";

/// 全部合法状态（按流转顺序）。
pub const STATUSES: [&str; 5] = [COLLECTED, STORED, PROCESSING, TRANSFERRED, ARCHIVED];

/// 允许的初始状态（登记 / 批量导入），archived 不能作为初始状态。
pub const INITIAL_STATUSES: [&str; 4] = [COLLECTED, STORED, PROCESSING, TRANSFERRED];

pub fn is_valid_status(status: &str) -> bool {
    STATUSES.contains(&status)
}

pub fn is_valid_initial_status(status: &str) -> bool {
    INITIAL_STATUSES.contains(&status)
}

fn status_index(status: &str) -> Option<usize> {
    STATUSES.iter().position(|&s| s == status)
}

/// 给定状态的下一个状态；终态 archived 返回 None。
pub fn next_status(status: &str) -> Option<&'static str> {
    status_index(status).and_then(|i| STATUSES.get(i + 1).copied())
}

/// 校验状态值是否合法（用于外部输入）。
pub fn ensure_valid_status(status: &str) -> Result<(), AppError> {
    if is_valid_status(status) {
        Ok(())
    } else {
        Err(AppError::invalid_status(
            format!("unknown status: {status}"),
            json!({"status": status, "allowed": STATUSES}),
        ))
    }
}

/// 校验初始状态是否合法（登记 / 批量导入用）。
pub fn ensure_valid_initial_status(status: &str) -> Result<(), AppError> {
    if is_valid_initial_status(status) {
        Ok(())
    } else {
        Err(AppError::invalid_status(
            format!("invalid initial status: {status}"),
            json!({"initial_status": status, "allowed": INITIAL_STATUSES}),
        ))
    }
}

/// 校验 from -> to 是否为合法流转：只允许流转到紧邻的下一个状态。
pub fn validate_transition(from: &str, to: &str) -> Result<(), AppError> {
    ensure_valid_status(to)?;
    let allowed_next = next_status(from);
    if allowed_next == Some(to) {
        Ok(())
    } else {
        Err(AppError::conflict(
            "INVALID_STATUS_TRANSITION",
            format!("cannot transition from {from} to {to}"),
            json!({
                "from_status": from,
                "to_status": to,
                "allowed_next": allowed_next,
            }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_transitions_only() {
        assert!(validate_transition(COLLECTED, STORED).is_ok());
        assert!(validate_transition(STORED, PROCESSING).is_ok());
        assert!(validate_transition(PROCESSING, TRANSFERRED).is_ok());
        assert!(validate_transition(TRANSFERRED, ARCHIVED).is_ok());
        // 跳状态 / 回退 / 终态再流转均不允许
        assert!(validate_transition(COLLECTED, PROCESSING).is_err());
        assert!(validate_transition(COLLECTED, ARCHIVED).is_err());
        assert!(validate_transition(STORED, COLLECTED).is_err());
        assert!(validate_transition(ARCHIVED, STORED).is_err());
        assert!(validate_transition(STORED, STORED).is_err());
    }

    #[test]
    fn unknown_status_rejected() {
        assert!(validate_transition(COLLECTED, "destroyed").is_err());
        assert!(ensure_valid_status("destroyed").is_err());
        assert!(ensure_valid_initial_status(ARCHIVED).is_err());
        assert!(ensure_valid_initial_status(COLLECTED).is_ok());
    }
}

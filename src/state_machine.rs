use crate::error::AppError;

pub const STATUS_COLLECTED: &str = "collected";
pub const STATUS_STORED: &str = "stored";
pub const STATUS_PROCESSING: &str = "processing";
pub const STATUS_TRANSFERRED: &str = "transferred";
pub const STATUS_ARCHIVED: &str = "archived";

pub const ALL_STATUSES: [&str; 5] = [
    STATUS_COLLECTED,
    STATUS_STORED,
    STATUS_PROCESSING,
    STATUS_TRANSFERRED,
    STATUS_ARCHIVED,
];

pub fn is_valid_status(status: &str) -> bool {
    ALL_STATUSES.contains(&status)
}

pub fn is_valid_initial_status(status: &str) -> bool {
    matches!(
        status,
        STATUS_COLLECTED | STATUS_STORED
    )
}

pub fn can_transition(from: &str, to: &str) -> bool {
    if from == to {
        return false;
    }
    match (from, to) {
        (STATUS_COLLECTED, STATUS_STORED) => true,
        (STATUS_COLLECTED, STATUS_PROCESSING) => true,
        (STATUS_STORED, STATUS_PROCESSING) => true,
        (STATUS_STORED, STATUS_TRANSFERRED) => true,
        (STATUS_PROCESSING, STATUS_STORED) => true,
        (STATUS_PROCESSING, STATUS_TRANSFERRED) => true,
        (STATUS_TRANSFERRED, STATUS_STORED) => true,
        (STATUS_TRANSFERRED, STATUS_ARCHIVED) => true,
        (STATUS_TRANSFERRED, STATUS_PROCESSING) => true,
        (STATUS_STORED, STATUS_ARCHIVED) => true,
        _ => false,
    }
}

pub fn validate_initial_status(status: &str) -> Result<(), AppError> {
    if !is_valid_status(status) {
        return Err(AppError::unprocessable(
            "invalid_status",
            format!("status '{}' is not recognized", status),
        ));
    }
    if !is_valid_initial_status(status) {
        return Err(AppError::unprocessable(
            "invalid_initial_status",
            format!(
                "initial status must be '{}' or '{}'",
                STATUS_COLLECTED, STATUS_STORED
            ),
        ));
    }
    Ok(())
}

pub fn validate_transition(from: &str, to: &str) -> Result<(), AppError> {
    if !is_valid_status(to) {
        return Err(AppError::unprocessable(
            "invalid_status",
            format!("target status '{}' is not recognized", to),
        ));
    }
    if !can_transition(from, to) {
        return Err(AppError::unprocessable(
            "illegal_transition",
            format!("cannot transition sample from '{}' to '{}'", from, to),
        ));
    }
    Ok(())
}

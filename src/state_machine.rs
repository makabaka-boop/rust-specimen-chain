use crate::error::{AppError, AppResult};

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

fn status_rank(status: &str) -> Option<usize> {
    ALL_STATUSES.iter().position(|s| *s == status)
}

pub fn is_valid_status(status: &str) -> bool {
    status_rank(status).is_some()
}

pub fn is_valid_initial_status(status: &str) -> bool {
    status == STATUS_COLLECTED
}

pub fn can_transition(from: &str, to: &str) -> bool {
    if from == to {
        return false;
    }
    if from == STATUS_ARCHIVED {
        return false;
    }
    match (status_rank(from), status_rank(to)) {
        (Some(f), Some(t)) => {
            let diff = (t as isize - f as isize).abs();
            diff == 1
        }
        _ => false,
    }
}

pub fn validate_transition(from: &str, to: &str) -> AppResult<()> {
    if !is_valid_status(to) {
        return Err(AppError::Validation(format!(
            "invalid target status: '{}'. allowed: {:?}",
            to, ALL_STATUSES
        )));
    }
    if !can_transition(from, to) {
        return Err(AppError::InvalidStateTransition(format!(
            "cannot transition from '{}' to '{}': must move to adjacent status without skipping; archived is terminal",
            from, to
        )));
    }
    Ok(())
}

pub fn validate_initial_status(status: &str) -> AppResult<()> {
    if !is_valid_status(status) {
        return Err(AppError::Validation(format!(
            "invalid status: '{}'. allowed: {:?}",
            status, ALL_STATUSES
        )));
    }
    if !is_valid_initial_status(status) {
        return Err(AppError::Validation(format!(
            "initial status must be '{}', got '{}'",
            STATUS_COLLECTED, status
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_forward_transitions() {
        assert!(can_transition(STATUS_COLLECTED, STATUS_STORED));
        assert!(can_transition(STATUS_STORED, STATUS_PROCESSING));
        assert!(can_transition(STATUS_PROCESSING, STATUS_TRANSFERRED));
        assert!(can_transition(STATUS_TRANSFERRED, STATUS_ARCHIVED));
    }

    #[test]
    fn test_valid_backward_transitions() {
        assert!(can_transition(STATUS_STORED, STATUS_COLLECTED));
        assert!(can_transition(STATUS_PROCESSING, STATUS_STORED));
        assert!(can_transition(STATUS_TRANSFERRED, STATUS_PROCESSING));
    }

    #[test]
    fn test_cannot_skip_statuses() {
        assert!(!can_transition(STATUS_COLLECTED, STATUS_PROCESSING));
        assert!(!can_transition(STATUS_COLLECTED, STATUS_TRANSFERRED));
        assert!(!can_transition(STATUS_COLLECTED, STATUS_ARCHIVED));
        assert!(!can_transition(STATUS_STORED, STATUS_TRANSFERRED));
        assert!(!can_transition(STATUS_STORED, STATUS_ARCHIVED));
        assert!(!can_transition(STATUS_PROCESSING, STATUS_ARCHIVED));
    }

    #[test]
    fn test_archived_is_terminal() {
        assert!(!can_transition(STATUS_ARCHIVED, STATUS_TRANSFERRED));
        assert!(!can_transition(STATUS_ARCHIVED, STATUS_COLLECTED));
        assert!(!can_transition(STATUS_ARCHIVED, STATUS_ARCHIVED));
    }

    #[test]
    fn test_same_status_not_allowed() {
        for s in ALL_STATUSES {
            assert!(!can_transition(s, s));
        }
    }

    #[test]
    fn test_initial_status() {
        assert!(is_valid_initial_status(STATUS_COLLECTED));
        assert!(!is_valid_initial_status(STATUS_STORED));
        assert!(!is_valid_initial_status(STATUS_PROCESSING));
    }
}

//! Sample status state machine.
//!
//! The lifecycle is strictly ordered and no key state may be skipped:
//!
//! ```text
//! collected -> stored -> processing -> transferred -> archived
//! ```
//!
//! A transition is only valid when it advances to the immediately following
//! status. `archived` is terminal. Registration may start at `collected` only
//! (the single legal initial status).

use crate::error::AppError;

/// The five legal statuses, in lifecycle order.
pub const STATUSES: [&str; 5] = [
    "collected",
    "stored",
    "processing",
    "transferred",
    "archived",
];

/// The only status a freshly registered / imported sample may hold.
pub const INITIAL_STATUS: &str = "collected";

/// Return the ordinal position of a status, or `None` if unknown.
pub fn rank(status: &str) -> Option<usize> {
    STATUSES.iter().position(|s| *s == status)
}

/// Validate that `status` is one of the known statuses.
pub fn is_valid_status(status: &str) -> bool {
    rank(status).is_some()
}

/// Validate a proposed transition `from -> to`.
///
/// Returns `Ok(())` when the transition advances by exactly one step. Errors:
/// - `INVALID_STATUS` when either status is unknown,
/// - `INVALID_TRANSITION` when the step is not the immediate successor
///   (covers skipping, staying put and moving backwards).
pub fn validate_transition(from: &str, to: &str) -> Result<(), AppError> {
    let from_rank = rank(from).ok_or_else(|| {
        AppError::validation(format!("unknown current status '{from}'"))
    })?;
    let to_rank = rank(to).ok_or_else(|| {
        AppError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "INVALID_STATUS",
            format!("unknown target status '{to}'"),
        )
    })?;

    if to_rank == from_rank + 1 {
        Ok(())
    } else {
        Err(AppError::new(
            axum::http::StatusCode::CONFLICT,
            "INVALID_TRANSITION",
            format!("cannot move from '{from}' to '{to}'; key states cannot be skipped"),
        )
        .with_details(serde_json::json!({
            "from_status": from,
            "to_status": to,
            "allowed_next": STATUSES.get(from_rank + 1),
        })))
    }
}

/// Validate that a status is acceptable as an initial status on registration.
pub fn validate_initial_status(status: &str) -> Result<(), AppError> {
    if status == INITIAL_STATUS {
        Ok(())
    } else {
        Err(AppError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "INVALID_INITIAL_STATUS",
            format!("initial status must be '{INITIAL_STATUS}', got '{status}'"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advancing_one_step_is_valid() {
        assert!(validate_transition("collected", "stored").is_ok());
        assert!(validate_transition("processing", "transferred").is_ok());
        assert!(validate_transition("transferred", "archived").is_ok());
    }

    #[test]
    fn skipping_or_reversing_is_rejected() {
        // skip a state
        assert!(validate_transition("collected", "processing").is_err());
        // jump straight to archived
        assert!(validate_transition("stored", "archived").is_err());
        // move backwards
        assert!(validate_transition("processing", "stored").is_err());
        // no-op
        assert!(validate_transition("stored", "stored").is_err());
        // unknown target
        assert!(validate_transition("stored", "frozen").is_err());
    }

    #[test]
    fn only_collected_is_a_valid_initial_status() {
        assert!(validate_initial_status("collected").is_ok());
        assert!(validate_initial_status("stored").is_err());
        assert!(validate_initial_status("archived").is_err());
    }
}

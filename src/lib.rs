//! Library crate for the specimen chain-of-custody tracking service.
//!
//! Modules are split by responsibility so routing, database access, the state
//! machine, occupancy checks, error handling and models each live on their own.

pub mod db;
pub mod error;
pub mod models;
pub mod occupancy;
pub mod state_machine;
pub mod routes;

use axum::Router;
use sqlx::SqlitePool;

/// Shared application state handed to every handler.
#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
}

/// Build the full axum application from an initialised pool.
///
/// The schema is expected to already be applied (see [`db::run_migrations`]).
pub fn build_app(pool: SqlitePool) -> Router {
    let state = AppState { pool };
    routes::router(state)
}

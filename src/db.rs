//! Database access layer: pool creation and schema migration.
//!
//! All persistence uses SQLite via `sqlx`. The schema models batches, samples,
//! storage locations, status logs, issue flags and audit events. A partial
//! unique index enforces that a single physical slot holds at most one
//! non-archived sample at a time (belt-and-braces alongside the application
//! level check in [`crate::occupancy`]).

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

/// Create a connection pool for the given SQLite URL, enabling foreign keys.
pub async fn init_pool(db_url: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(db_url)?
        .create_if_missing(true)
        .foreign_keys(true);

    SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await
}

/// Apply the schema. Idempotent: safe to call on every start-up.
pub async fn run_migrations(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query(SCHEMA_SQL).execute(pool).await?;
    Ok(())
}

/// The full schema as a single batch of statements.
const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS batches (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_code   TEXT NOT NULL UNIQUE,
    project_name TEXT NOT NULL,
    owner_name   TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    remark       TEXT
);

CREATE TABLE IF NOT EXISTS locations (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    area         TEXT NOT NULL,
    freezer_code TEXT NOT NULL,
    shelf_code   TEXT NOT NULL,
    slot_code    TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    UNIQUE (area, freezer_code, shelf_code, slot_code)
);

CREATE TABLE IF NOT EXISTS samples (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_code     TEXT NOT NULL UNIQUE,
    batch_id        INTEGER NOT NULL REFERENCES batches(id),
    sample_type     TEXT NOT NULL,
    current_status  TEXT NOT NULL,
    location_id     INTEGER REFERENCES locations(id),
    last_handled_at TEXT NOT NULL
);

-- A physical slot may hold at most one non-archived sample at any time.
-- Archived samples release the slot (they are excluded from the index).
CREATE UNIQUE INDEX IF NOT EXISTS idx_active_location
    ON samples(location_id)
    WHERE location_id IS NOT NULL AND current_status != 'archived';

CREATE TABLE IF NOT EXISTS status_logs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_id     INTEGER NOT NULL REFERENCES samples(id),
    from_status   TEXT,
    to_status     TEXT NOT NULL,
    action        TEXT NOT NULL,
    operator_name TEXT NOT NULL,
    note          TEXT,
    created_at    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS issues (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_id   INTEGER NOT NULL REFERENCES samples(id),
    issue_type  TEXT NOT NULL,
    description TEXT,
    active      INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL,
    resolved_at TEXT
);

CREATE TABLE IF NOT EXISTS audit_events (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_type   TEXT NOT NULL,
    entity_id     INTEGER NOT NULL,
    action        TEXT NOT NULL,
    operator_name TEXT NOT NULL,
    old_value     TEXT,
    new_value     TEXT,
    reason        TEXT,
    created_at    TEXT NOT NULL
);
"#;

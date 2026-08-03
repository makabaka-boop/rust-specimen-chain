pub mod models;
pub mod repository;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

pub use repository::Repository;

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS batches (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_code TEXT NOT NULL UNIQUE,
    project_name TEXT NOT NULL,
    owner_name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    remark TEXT
);

CREATE TABLE IF NOT EXISTS locations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    area TEXT NOT NULL,
    freezer_code TEXT NOT NULL,
    shelf_code TEXT NOT NULL,
    slot_code TEXT NOT NULL,
    UNIQUE(area, freezer_code, shelf_code, slot_code)
);

CREATE TABLE IF NOT EXISTS samples (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_code TEXT NOT NULL UNIQUE,
    batch_id INTEGER NOT NULL,
    sample_type TEXT NOT NULL,
    current_status TEXT NOT NULL,
    location_id INTEGER,
    last_handled_at TEXT NOT NULL,
    FOREIGN KEY (batch_id) REFERENCES batches(id),
    FOREIGN KEY (location_id) REFERENCES locations(id)
);

CREATE TABLE IF NOT EXISTS status_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_id INTEGER NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    action TEXT NOT NULL,
    operator_name TEXT NOT NULL,
    note TEXT,
    location_id INTEGER,
    created_at TEXT NOT NULL,
    FOREIGN KEY (sample_id) REFERENCES samples(id),
    FOREIGN KEY (location_id) REFERENCES locations(id)
);

CREATE TABLE IF NOT EXISTS anomalies (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_id INTEGER NOT NULL,
    issue_type TEXT NOT NULL,
    description TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    resolved_at TEXT,
    FOREIGN KEY (sample_id) REFERENCES samples(id)
);

CREATE TABLE IF NOT EXISTS audit_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_type TEXT NOT NULL,
    entity_id INTEGER NOT NULL,
    action TEXT NOT NULL,
    operator_name TEXT NOT NULL,
    old_value TEXT,
    new_value TEXT,
    reason TEXT,
    location_id INTEGER,
    created_at TEXT NOT NULL,
    FOREIGN KEY (location_id) REFERENCES locations(id)
);

CREATE INDEX IF NOT EXISTS idx_samples_batch_id ON samples(batch_id);
CREATE INDEX IF NOT EXISTS idx_samples_status ON samples(current_status);
CREATE INDEX IF NOT EXISTS idx_samples_location ON samples(location_id);
CREATE INDEX IF NOT EXISTS idx_status_logs_sample ON status_logs(sample_id);
CREATE INDEX IF NOT EXISTS idx_status_logs_location ON status_logs(location_id);
CREATE INDEX IF NOT EXISTS idx_status_logs_created ON status_logs(created_at);
CREATE INDEX IF NOT EXISTS idx_anomalies_sample ON anomalies(sample_id);
CREATE INDEX IF NOT EXISTS idx_anomalies_active ON anomalies(active);
CREATE UNIQUE INDEX IF NOT EXISTS idx_anomalies_active_unique
    ON anomalies(sample_id, issue_type) WHERE active = 1;
CREATE INDEX IF NOT EXISTS idx_audit_entity ON audit_events(entity_type, entity_id);
CREATE INDEX IF NOT EXISTS idx_audit_operator ON audit_events(operator_name);
CREATE INDEX IF NOT EXISTS idx_audit_location ON audit_events(location_id);
"#;

pub async fn init_pool(database_url: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;

    sqlx::query(SCHEMA).execute(&pool).await?;

    Ok(pool)
}

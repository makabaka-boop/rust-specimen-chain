//! SQLite 访问层：连接池、建表，以及按实体拆分的读写模块。

pub mod audits;
pub mod batches;
pub mod issues;
pub mod locations;
pub mod logs;
pub mod samples;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

/// 数据库 schema。位置占用通过部分唯一索引兜底：
/// 同一位置最多存在一个 location_id 相同且未归档的样本。
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS batches (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_code   TEXT NOT NULL UNIQUE,
    project_name TEXT NOT NULL,
    owner_name   TEXT NOT NULL,
    remark       TEXT,
    created_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS locations (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    area         TEXT NOT NULL,
    freezer_code TEXT NOT NULL,
    shelf_code   TEXT NOT NULL,
    slot_code    TEXT NOT NULL,
    UNIQUE (area, freezer_code, shelf_code, slot_code)
);

CREATE TABLE IF NOT EXISTS samples (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_code     TEXT NOT NULL UNIQUE,
    batch_id        INTEGER NOT NULL REFERENCES batches(id),
    sample_type     TEXT NOT NULL,
    current_status  TEXT NOT NULL,
    location_id     INTEGER REFERENCES locations(id),
    last_handled_at TEXT NOT NULL,
    created_at      TEXT NOT NULL
);

-- 同一位置同一时刻只允许一个未归档样本（归档后 location_id 置空即释放）
CREATE UNIQUE INDEX IF NOT EXISTS uq_samples_active_location
    ON samples(location_id)
    WHERE location_id IS NOT NULL AND current_status != 'archived';

CREATE INDEX IF NOT EXISTS idx_samples_batch ON samples(batch_id, id);
CREATE INDEX IF NOT EXISTS idx_samples_status ON samples(current_status, id);

CREATE TABLE IF NOT EXISTS status_logs (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_id        INTEGER NOT NULL REFERENCES samples(id),
    from_status      TEXT,
    to_status        TEXT NOT NULL,
    action           TEXT NOT NULL,
    operator_name    TEXT NOT NULL,
    note             TEXT,
    from_location_id INTEGER REFERENCES locations(id),
    to_location_id   INTEGER REFERENCES locations(id),
    created_at       TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_status_logs_sample ON status_logs(sample_id, id);
CREATE INDEX IF NOT EXISTS idx_status_logs_from_location ON status_logs(from_location_id, id);
CREATE INDEX IF NOT EXISTS idx_status_logs_to_location ON status_logs(to_location_id, id);

CREATE TABLE IF NOT EXISTS issue_flags (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    sample_id   INTEGER NOT NULL REFERENCES samples(id),
    issue_type  TEXT NOT NULL,
    description TEXT,
    active      INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL,
    resolved_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_issue_flags_sample ON issue_flags(sample_id, active);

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

CREATE INDEX IF NOT EXISTS idx_audit_events_entity ON audit_events(entity_type, entity_id, id);
"#;

/// 创建连接池（文件库会自动创建；内存库用于测试）。
pub async fn create_pool(database_url: &str) -> Result<SqlitePool, sqlx::Error> {
    create_pool_bounded(database_url, 5).await
}

/// 创建限定连接数的连接池（内存库测试需 max_connections=1 以共享同一连接）。
pub async fn create_pool_bounded(database_url: &str, max_connections: u32) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .foreign_keys(true);
    SqlitePoolOptions::new()
        .max_connections(max_connections)
        .connect_with(options)
        .await
}

/// 建表（幂等）。
pub async fn run_migrations(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(SCHEMA).execute(pool).await?;
    Ok(())
}

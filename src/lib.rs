//! 实验样本链路追踪服务库入口。
//! 模块拆分：
//! - `config`        启动配置（端口 / 数据库）
//! - `error`         统一错误响应格式与 API JSON 提取器
//! - `models`        实体与请求/响应结构（snake_case 字段）
//! - `state_machine` 样本状态机（状态合法性 + 顺序流转约束）
//! - `occupancy`     位置占用校验（同一位置同一时刻仅一个未归档样本）
//! - `issue_guard`   异常阻断（存在 active 异常标记时不允许归档）
//! - `db`            SQLite 访问层（建表 + 各实体读写）
//! - `routes`        HTTP 路由与处理器（/api/v1 前缀）

pub mod config;
pub mod consistency;
pub mod db;
pub mod error;
pub mod issue_guard;
pub mod models;
pub mod occupancy;
pub mod routes;
pub mod state_machine;
pub mod util;
pub mod validate;

use sqlx::SqlitePool;

/// 构建完整的 HTTP 应用（挂载全部 /api/v1 路由）。
pub fn build_app(pool: SqlitePool) -> axum::Router {
    routes::router(pool)
}

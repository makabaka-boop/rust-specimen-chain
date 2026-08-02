//! 小工具函数。

use chrono::{SecondsFormat, Utc};

/// 当前 UTC 时间，RFC3339 格式（秒级），统一用于 created_at / last_handled_at 等字段。
pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

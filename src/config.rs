//! 服务启动配置，支持环境变量覆盖。

pub struct Config {
    pub host: String,
    pub port: u16,
    pub database_url: String,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            host: std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string()),
            port: std::env::var("PORT")
                .ok()
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(18101),
            database_url: std::env::var("DATABASE_URL")
                .unwrap_or_else(|_| "sqlite:specimen_chain.db".to_string()),
        }
    }
}

use std::net::SocketAddr;
use tracing_subscriber::EnvFilter;

use rust_specimen_chain::{db, routes, services};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let database_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite:specimen_chain.db?mode=rwc".into());

    let pool = db::init_pool(&database_url).await?;
    tracing::info!("database initialized at {}", database_url);

    let services = services::Services::new(pool);
    let app = routes::app_router(services);

    let addr: SocketAddr = ([0, 0, 0, 0], 18101).into();
    tracing::info!("listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

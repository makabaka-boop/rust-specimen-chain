use std::net::SocketAddr;

use rust_specimen_chain::db::init_pool;
use rust_specimen_chain::routes::build_router;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,rust_specimen_chain=debug")),
        )
        .init();

    let pool = init_pool().await?;
    let app = build_router(pool).layer(TraceLayer::new_for_http());

    let addr: SocketAddr = ([0, 0, 0, 0], 18101).into();
    tracing::info!("specimen-chain API listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

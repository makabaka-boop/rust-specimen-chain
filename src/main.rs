//! Binary entry point: initialises the SQLite database and serves the API on
//! port 18101.

use specimen_chain::{build_app, db};
use std::net::SocketAddr;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The database file lives next to the binary's working directory. Override
    // with SPECIMEN_CHAIN_DB for tests / alternate deployments.
    let db_url = std::env::var("SPECIMEN_CHAIN_DB")
        .unwrap_or_else(|_| "sqlite://specimen_chain.db?mode=rwc".to_string());

    let pool = db::init_pool(&db_url).await?;
    db::run_migrations(&pool).await?;

    let app = build_app(pool);

    let addr = SocketAddr::from(([0, 0, 0, 0], 18101));
    println!("specimen-chain listening on http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

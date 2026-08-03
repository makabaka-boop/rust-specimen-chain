use rust_specimen_chain::{build_app, config::Config, db};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env();
    let pool = db::create_pool(&config.database_url).await?;
    db::run_migrations(&pool).await?;

    let app = build_app(pool);
    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr).await?;
    println!("specimen chain service listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}

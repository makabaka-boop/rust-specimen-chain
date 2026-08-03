use sqlx::SqlitePool;
use tokio::net::TcpListener;

pub struct TestApp {
    pub address: String,
    pub pool: SqlitePool,
    pub client: reqwest::Client,
}

impl TestApp {
    pub async fn spawn() -> Self {
        let db_path = format!("sqlite:file:test_{}?mode=memory&cache=shared", uuid::Uuid::new_v4());
        let pool = rust_specimen_chain::db::init_pool(&db_path)
            .await
            .expect("failed to init test db");

        let services = rust_specimen_chain::services::Services::new(pool.clone());
        let app = rust_specimen_chain::routes::app_router(services);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let address = format!("http://{}", addr);
        TestApp {
            address,
            pool,
            client: reqwest::Client::new(),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.address, path)
    }

    pub async fn create_batch(&self, code: &str, project: &str, owner: &str) -> reqwest::Response {
        self.client
            .post(self.url("/api/v1/batches"))
            .json(&serde_json::json!({
                "batch_code": code,
                "project_name": project,
                "owner_name": owner,
            }))
            .send()
            .await
            .unwrap()
    }

    pub async fn create_location(
        &self,
        area: &str,
        freezer: &str,
        shelf: &str,
        slot: &str,
    ) -> reqwest::Response {
        self.client
            .post(self.url("/api/v1/locations"))
            .json(&serde_json::json!({
                "area": area,
                "freezer_code": freezer,
                "shelf_code": shelf,
                "slot_code": slot,
            }))
            .send()
            .await
            .unwrap()
    }

    pub async fn register_sample(
        &self,
        code: &str,
        batch_id: i64,
        sample_type: &str,
        location_id: Option<i64>,
    ) -> reqwest::Response {
        let mut body = serde_json::json!({
            "sample_code": code,
            "batch_id": batch_id,
            "sample_type": sample_type,
            "operator_name": "tester",
        });
        if let Some(loc) = location_id {
            body["location_id"] = serde_json::json!(loc);
        }
        self.client
            .post(self.url("/api/v1/samples"))
            .json(&body)
            .send()
            .await
            .unwrap()
    }
}

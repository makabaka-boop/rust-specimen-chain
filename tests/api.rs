//! End-to-end integration tests driving the real axum app over HTTP against a
//! temporary SQLite database.

use serde_json::{json, Value};
use specimen_chain::{build_app, db};
use std::net::SocketAddr;

/// Spin up the app on an ephemeral port backed by a unique temp DB file.
/// Returns the base URL like `http://127.0.0.1:PORT`.
static DB_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn spawn_app() -> String {
    let seq = DB_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let unique = format!(
        "{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        seq
    );
    let path = std::env::temp_dir().join(format!("specimen_chain_test_{unique}.db"));
    let db_url = format!("sqlite://{}?mode=rwc", path.display());

    let pool = db::init_pool(&db_url).await.expect("pool");
    db::run_migrations(&pool).await.expect("migrate");
    let app = build_app(pool);

    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    format!("http://{addr}")
}

/// Like [`spawn_app`] but also returns the shared pool so a test can tamper
/// with rows directly (used to force a status-log inconsistency).
async fn spawn_app_with_pool() -> (String, sqlx::SqlitePool) {
    let seq = DB_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let unique = format!(
        "{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        seq
    );
    let path = std::env::temp_dir().join(format!("specimen_chain_test_{unique}.db"));
    let db_url = format!("sqlite://{}?mode=rwc", path.display());

    let pool = db::init_pool(&db_url).await.expect("pool");
    db::run_migrations(&pool).await.expect("migrate");
    let app = build_app(pool.clone());

    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    (format!("http://{addr}"), pool)
}

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

async fn create_batch(base: &str, code: &str) -> i64 {
    let resp = client()
        .post(format!("{base}/api/v1/batches"))
        .json(&json!({
            "batch_code": code,
            "project_name": "proj",
            "owner_name": "alice",
            "remark": "r"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    let body: Value = resp.json().await.unwrap();
    body["id"].as_i64().unwrap()
}

async fn create_location(base: &str, slot: &str) -> i64 {
    let resp = client()
        .post(format!("{base}/api/v1/locations"))
        .json(&json!({
            "area": "A",
            "freezer_code": "F1",
            "shelf_code": "S1",
            "slot_code": slot
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    resp.json::<Value>().await.unwrap()["id"].as_i64().unwrap()
}

async fn register_sample(base: &str, batch_id: i64, code: &str, loc: Option<i64>) -> i64 {
    let resp = client()
        .post(format!("{base}/api/v1/samples"))
        .json(&json!({
            "sample_code": code,
            "batch_id": batch_id,
            "sample_type": "blood",
            "location_id": loc,
            "operator_name": "bob"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201, "register failed");
    resp.json::<Value>().await.unwrap()["id"].as_i64().unwrap()
}

async fn update_status(base: &str, sample_id: i64, to: &str) -> reqwest::Response {
    client()
        .put(format!("{base}/api/v1/samples/{sample_id}/status"))
        .json(&json!({ "to_status": to, "operator_name": "bob" }))
        .send()
        .await
        .unwrap()
}

// --- Tests -------------------------------------------------------------------

#[tokio::test]
async fn create_batch_and_reject_duplicate() {
    let base = spawn_app().await;
    let _ = create_batch(&base, "B1").await;

    // duplicate batch code -> 409
    let resp = client()
        .post(format!("{base}/api/v1/batches"))
        .json(&json!({"batch_code":"B1","project_name":"p","owner_name":"o"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "DUPLICATE_BATCH_CODE");
    assert!(body["message"].is_string());
    assert!(body["details"].is_object());
}

#[tokio::test]
async fn error_response_shape_is_fixed() {
    let base = spawn_app().await;
    // missing required fields -> validation error with the canonical shape
    let resp = client()
        .post(format!("{base}/api/v1/batches"))
        .json(&json!({"batch_code":"","project_name":"p","owner_name":"o"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    let body: Value = resp.json().await.unwrap();
    assert!(body.get("error_code").is_some());
    assert!(body.get("message").is_some());
    assert!(body.get("details").is_some());
    assert_eq!(body["error_code"], "VALIDATION_ERROR");
}

#[tokio::test]
async fn full_lifecycle_transitions_succeed() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;

    for to in ["stored", "processing", "transferred", "archived"] {
        let resp = update_status(&base, sid, to).await;
        assert_eq!(resp.status(), 200, "transition to {to} failed");
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["current_status"], to);
    }
}

#[tokio::test]
async fn skipping_states_is_rejected() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;

    // collected -> processing skips stored
    let resp = update_status(&base, sid, "processing").await;
    assert_eq!(resp.status(), 409);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "INVALID_TRANSITION");
}

#[tokio::test]
async fn active_issue_blocks_archive() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;

    // advance to transferred
    for to in ["stored", "processing", "transferred"] {
        assert_eq!(update_status(&base, sid, to).await.status(), 200);
    }

    // flag an issue
    let resp = client()
        .post(format!("{base}/api/v1/samples/{sid}/issues"))
        .json(&json!({"issue_type":"contamination","description":"d","operator_name":"bob"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    let issue_id = resp.json::<Value>().await.unwrap()["id"].as_i64().unwrap();

    // archive blocked
    let resp = update_status(&base, sid, "archived").await;
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "ACTIVE_ISSUE_BLOCKS_ARCHIVE"
    );

    // resolve then archive succeeds
    let resp = client()
        .post(format!("{base}/api/v1/issues/{issue_id}/resolve"))
        .json(&json!({"operator_name":"bob","reason":"cleaned"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    assert_eq!(update_status(&base, sid, "archived").await.status(), 200);
}

#[tokio::test]
async fn location_occupancy_enforced_and_released_on_archive() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc = create_location(&base, "SLOT1").await;

    let _s1 = register_sample(&base, bid, "S1", Some(loc)).await;

    // second sample into the same occupied slot -> 409
    let resp = client()
        .post(format!("{base}/api/v1/samples"))
        .json(&json!({
            "sample_code":"S2","batch_id":bid,"sample_type":"blood",
            "location_id":loc,"operator_name":"bob"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "LOCATION_OCCUPIED"
    );

    // archive S1 to free the slot
    let s1_id = _s1;
    for to in ["stored", "processing", "transferred", "archived"] {
        assert_eq!(update_status(&base, s1_id, to).await.status(), 200);
    }

    // now S2 can take the slot
    let _s2 = register_sample(&base, bid, "S2", Some(loc)).await;
}

#[tokio::test]
async fn duplicate_active_issue_type_rejected() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;

    let flag = || {
        client()
            .post(format!("{base}/api/v1/samples/{sid}/issues"))
            .json(&json!({"issue_type":"leak","operator_name":"bob"}))
            .send()
    };
    assert_eq!(flag().await.unwrap().status(), 201);
    let resp = flag().await.unwrap();
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "DUPLICATE_ACTIVE_ISSUE"
    );
}

#[tokio::test]
async fn bulk_import_success_writes_logs_and_audit() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;

    let resp = client()
        .post(format!("{base}/api/v1/samples/bulk-import"))
        .json(&json!({
            "batch_id": bid,
            "operator_name": "importer",
            "samples": [
                {"sample_code":"I1","sample_type":"blood"},
                {"sample_code":"I2","sample_type":"tissue"}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["imported_count"], 2);
    let ids = body["sample_ids"].as_array().unwrap();
    let first = ids[0].as_i64().unwrap();

    // created status log exists
    let logs: Value = client()
        .get(format!("{base}/api/v1/samples/{first}/status-logs"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let arr = logs.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["to_status"], "collected");
    assert_eq!(arr[0]["action"], "created");

    // audit event exists for this sample
    let audit: Value = client()
        .get(format!("{base}/api/v1/audit?sample_id={first}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(audit.as_array().unwrap().iter().any(|e| e["action"] == "created"));
}

#[tokio::test]
async fn bulk_import_rolls_back_on_duplicate_code() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;

    let resp = client()
        .post(format!("{base}/api/v1/samples/bulk-import"))
        .json(&json!({
            "batch_id": bid,
            "operator_name": "importer",
            "samples": [
                {"sample_code":"D1","sample_type":"blood"},
                {"sample_code":"D1","sample_type":"tissue"}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "DUPLICATE_SAMPLE_CODE"
    );

    // nothing was imported (batch has zero samples)
    let samples: Value = client()
        .get(format!("{base}/api/v1/batches/{bid}/samples"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(samples.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn bulk_import_rolls_back_on_empty_type_or_bad_status() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;

    // empty sample_type
    let resp = client()
        .post(format!("{base}/api/v1/samples/bulk-import"))
        .json(&json!({
            "batch_id": bid, "operator_name":"imp",
            "samples":[{"sample_code":"E1","sample_type":"blood"},{"sample_code":"E2","sample_type":""}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    // illegal initial status
    let resp = client()
        .post(format!("{base}/api/v1/samples/bulk-import"))
        .json(&json!({
            "batch_id": bid, "operator_name":"imp",
            "samples":[{"sample_code":"E3","sample_type":"blood","initial_status":"archived"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "INVALID_INITIAL_STATUS"
    );

    // whole thing rolled back both times
    let samples: Value = client()
        .get(format!("{base}/api/v1/batches/{bid}/samples"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(samples.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn bulk_import_rolls_back_on_occupied_or_duplicate_slot() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc = create_location(&base, "SLOT1").await;

    // two payload items claim the same slot
    let resp = client()
        .post(format!("{base}/api/v1/samples/bulk-import"))
        .json(&json!({
            "batch_id": bid, "operator_name":"imp",
            "samples":[
                {"sample_code":"C1","sample_type":"blood","location_id":loc},
                {"sample_code":"C2","sample_type":"blood","location_id":loc}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "LOCATION_OCCUPIED"
    );

    let samples: Value = client()
        .get(format!("{base}/api/v1/batches/{bid}/samples"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(samples.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn filter_samples_by_status() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let s1 = register_sample(&base, bid, "S1", None).await;
    let _s2 = register_sample(&base, bid, "S2", None).await;
    assert_eq!(update_status(&base, s1, "stored").await.status(), 200);

    let stored: Value = client()
        .get(format!("{base}/api/v1/samples?status=stored"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stored.as_array().unwrap().len(), 1);
    assert_eq!(stored[0]["sample_code"], "S1");

    let collected: Value = client()
        .get(format!("{base}/api/v1/samples?status=collected"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(collected.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn location_current_sample_and_movements() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let loc2 = create_location(&base, "SLOT2").await;
    let sid = register_sample(&base, bid, "S1", Some(loc1)).await;

    // current sample of loc1 is S1
    let cur: Value = client()
        .get(format!("{base}/api/v1/locations/{loc1}/current-sample"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cur["occupied"], true);
    assert_eq!(cur["sample"]["sample_code"], "S1");

    // move S1 to loc2
    let resp = client()
        .put(format!("{base}/api/v1/samples/{sid}/location"))
        .json(&json!({"location_id":loc2,"operator_name":"bob","reason":"reorg"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // loc2 movements should include a location_move event referencing loc2
    let mv: Value = client()
        .get(format!("{base}/api/v1/locations/{loc2}/movements"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!mv.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn audit_query_by_sample_and_operator() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;
    assert_eq!(update_status(&base, sid, "stored").await.status(), 200);

    // by sample_id
    let by_sample: Value = client()
        .get(format!("{base}/api/v1/audit?sample_id={sid}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(by_sample.as_array().unwrap().len() >= 2); // created + status_update

    // by operator
    let by_op: Value = client()
        .get(format!("{base}/api/v1/audit?operator_name=bob"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!by_op.as_array().unwrap().is_empty());

    // no filter -> 400
    let none = client()
        .get(format!("{base}/api/v1/audit"))
        .send()
        .await
        .unwrap();
    assert_eq!(none.status(), 400);
}

#[tokio::test]
async fn batch_issue_stats_reports_counts() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let s1 = register_sample(&base, bid, "S1", None).await;
    let _s2 = register_sample(&base, bid, "S2", None).await;

    client()
        .post(format!("{base}/api/v1/samples/{s1}/issues"))
        .json(&json!({"issue_type":"leak","operator_name":"bob"}))
        .send()
        .await
        .unwrap();

    let stats: Value = client()
        .get(format!("{base}/api/v1/batches/{bid}/issue-stats"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stats["total_samples"], 2);
    assert_eq!(stats["active_issues"], 1);
    assert_eq!(stats["samples_with_active_issues"], 1);
    assert_eq!(stats["resolved_issues"], 0);
    assert_eq!(stats["archive_blocked_samples"], 1);
    assert_eq!(stats["active_by_type"]["leak"], 1);
}

#[tokio::test]
async fn status_logs_record_full_history() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;
    assert_eq!(update_status(&base, sid, "stored").await.status(), 200);
    assert_eq!(update_status(&base, sid, "processing").await.status(), 200);

    let logs: Value = client()
        .get(format!("{base}/api/v1/samples/{sid}/status-logs"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let arr = logs.as_array().unwrap();
    assert_eq!(arr.len(), 3); // created + 2 transitions
    assert_eq!(arr[0]["to_status"], "collected");
    assert_eq!(arr[1]["from_status"], "collected");
    assert_eq!(arr[1]["to_status"], "stored");
    assert_eq!(arr[2]["to_status"], "processing");
}

#[tokio::test]
async fn not_found_paths_return_404() {
    let base = spawn_app().await;
    let resp = client()
        .get(format!("{base}/api/v1/samples/9999/status-logs"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 404);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "NOT_FOUND"
    );
}

// --- Tightened boundary tests (试运行后收紧) ---------------------------------

#[tokio::test]
async fn illegal_transition_variants_rejected() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;
    assert_eq!(update_status(&base, sid, "stored").await.status(), 200);

    // backwards
    let resp = update_status(&base, sid, "collected").await;
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "INVALID_TRANSITION"
    );

    // no-op / stay put
    let resp = update_status(&base, sid, "stored").await;
    assert_eq!(resp.status(), 409);

    // unknown target status
    let resp = update_status(&base, sid, "frozen").await;
    assert_eq!(resp.status(), 400);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "INVALID_STATUS"
    );
}

#[tokio::test]
async fn status_update_rejected_when_log_inconsistent() {
    // Directly tamper with the stored status so it diverges from the latest
    // status log, then confirm the update guard catches it.
    let (base, pool) = spawn_app_with_pool().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;

    // Force current_status to 'stored' without appending a matching log; the
    // latest log still says 'collected'.
    sqlx::query("UPDATE samples SET current_status = 'stored' WHERE id = ?")
        .bind(sid)
        .execute(&pool)
        .await
        .unwrap();

    let resp = update_status(&base, sid, "processing").await;
    assert_eq!(resp.status(), 409);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "STATUS_LOG_INCONSISTENT");
    assert_eq!(body["details"]["current_status"], "stored");
    assert_eq!(body["details"]["last_log_status"], "collected");
}

#[tokio::test]
async fn archived_sample_cannot_change_location() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let loc2 = create_location(&base, "SLOT2").await;
    let sid = register_sample(&base, bid, "S1", Some(loc1)).await;

    for to in ["stored", "processing", "transferred", "archived"] {
        assert_eq!(update_status(&base, sid, to).await.status(), 200);
    }

    let resp = client()
        .put(format!("{base}/api/v1/samples/{sid}/location"))
        .json(&json!({"location_id": loc2, "operator_name": "bob", "reason": "move"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "SAMPLE_ARCHIVED"
    );
}

#[tokio::test]
async fn archived_sample_cannot_receive_active_issue() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;
    for to in ["stored", "processing", "transferred", "archived"] {
        assert_eq!(update_status(&base, sid, to).await.status(), 200);
    }

    let resp = client()
        .post(format!("{base}/api/v1/samples/{sid}/issues"))
        .json(&json!({"issue_type": "leak", "operator_name": "bob"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "SAMPLE_ARCHIVED"
    );
}

#[tokio::test]
async fn location_move_writes_audit_with_old_new_operator_reason() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let loc2 = create_location(&base, "SLOT2").await;
    let sid = register_sample(&base, bid, "S1", Some(loc1)).await;

    let resp = client()
        .put(format!("{base}/api/v1/samples/{sid}/location"))
        .json(&json!({"location_id": loc2, "operator_name": "carol", "reason": "reorg"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Find the location_move audit event and verify its payload.
    let audit: Value = client()
        .get(format!("{base}/api/v1/audit?sample_id={sid}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mv = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "location_move")
        .expect("location_move audit event present");
    assert_eq!(mv["operator_name"], "carol");
    assert_eq!(mv["reason"], "reorg");
    // old_value / new_value are stored as JSON strings carrying location_id.
    assert!(mv["old_value"].as_str().unwrap().contains(&loc1.to_string()));
    assert!(mv["new_value"].as_str().unwrap().contains(&loc2.to_string()));
}

#[tokio::test]
async fn moving_into_occupied_slot_is_rejected() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let loc2 = create_location(&base, "SLOT2").await;
    let _s1 = register_sample(&base, bid, "S1", Some(loc1)).await;
    let s2 = register_sample(&base, bid, "S2", Some(loc2)).await;

    // Try to move S2 into loc1, already held by S1.
    let resp = client()
        .put(format!("{base}/api/v1/samples/{s2}/location"))
        .json(&json!({"location_id": loc1, "operator_name": "bob", "reason": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error_code"],
        "LOCATION_OCCUPIED"
    );
}

#[tokio::test]
async fn archiving_releases_slot_for_reuse_via_move() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let loc2 = create_location(&base, "SLOT2").await;
    let s1 = register_sample(&base, bid, "S1", Some(loc1)).await;
    let s2 = register_sample(&base, bid, "S2", Some(loc2)).await;

    // Archive S1 -> loc1 freed.
    for to in ["stored", "processing", "transferred", "archived"] {
        assert_eq!(update_status(&base, s1, to).await.status(), 200);
    }

    // S2 can now move into loc1.
    let resp = client()
        .put(format!("{base}/api/v1/samples/{s2}/location"))
        .json(&json!({"location_id": loc1, "operator_name": "bob", "reason": "reuse"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // loc1 current sample is now S2.
    let cur: Value = client()
        .get(format!("{base}/api/v1/locations/{loc1}/current-sample"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cur["occupied"], true);
    assert_eq!(cur["sample"]["sample_code"], "S2");
}

#[tokio::test]
async fn location_query_returns_current_sample_and_recent_movements_ordered() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let loc2 = create_location(&base, "SLOT2").await;

    // S1 starts in loc1 (created event references loc1).
    let s1 = register_sample(&base, bid, "S1", Some(loc1)).await;
    // Move S1 out to loc2 (move-out of loc1).
    assert_eq!(
        client()
            .put(format!("{base}/api/v1/samples/{s1}/location"))
            .json(&json!({"location_id": loc2, "operator_name": "bob", "reason": "m1"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    // Move S1 back into loc1 (move-in of loc1).
    assert_eq!(
        client()
            .put(format!("{base}/api/v1/samples/{s1}/location"))
            .json(&json!({"location_id": loc1, "operator_name": "bob", "reason": "m2"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // The location query bundles occupancy AND recent movements.
    let q: Value = client()
        .get(format!("{base}/api/v1/locations/{loc1}/current-sample"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(q["sample"]["sample_code"], "S1");
    let moves = q["recent_movements"].as_array().unwrap();
    // created(loc1) + move-out(loc1) + move-in(loc1) = 3 events touching loc1.
    assert_eq!(moves.len(), 3);
    // Newest first: ids strictly descending.
    let ids: Vec<i64> = moves.iter().map(|e| e["id"].as_i64().unwrap()).collect();
    assert!(ids.windows(2).all(|w| w[0] > w[1]), "movements not newest-first: {ids:?}");
    // Most recent event is the move-in with reason m2.
    assert_eq!(moves[0]["reason"], "m2");
    assert_eq!(moves[0]["action"], "location_move");
}

#[tokio::test]
async fn location_movements_capped_at_ten() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let loc2 = create_location(&base, "SLOT2").await;
    let sid = register_sample(&base, bid, "S1", Some(loc1)).await;

    // Ping-pong the sample between loc1 and loc2 many times so loc1 accrues
    // far more than 10 movement events.
    for i in 0..14 {
        let target = if i % 2 == 0 { loc2 } else { loc1 };
        assert_eq!(
            client()
                .put(format!("{base}/api/v1/samples/{sid}/location"))
                .json(&json!({"location_id": target, "operator_name": "bob", "reason": "p"}))
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
    }

    let moves: Value = client()
        .get(format!("{base}/api/v1/locations/{loc1}/movements"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(moves.as_array().unwrap().len(), 10);
}

// --- Issue module extension (批次风险 + 处理过程留痕) -------------------------

/// Helper: flag an issue and return its id.
async fn flag_issue(base: &str, sample_id: i64, issue_type: &str) -> i64 {
    let resp = client()
        .post(format!("{base}/api/v1/samples/{sample_id}/issues"))
        .json(&json!({"issue_type": issue_type, "description": "d", "operator_name": "bob"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    resp.json::<Value>().await.unwrap()["id"].as_i64().unwrap()
}

#[tokio::test]
async fn resolve_requires_operator_and_reason() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;
    let iid = flag_issue(&base, sid, "leak").await;

    // missing reason -> 400
    let resp = client()
        .post(format!("{base}/api/v1/issues/{iid}/resolve"))
        .json(&json!({"operator_name": "bob"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    // missing operator_name -> 400
    let resp = client()
        .post(format!("{base}/api/v1/issues/{iid}/resolve"))
        .json(&json!({"reason": "cleaned"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
}

#[tokio::test]
async fn resolve_writes_audit_event() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;
    let iid = flag_issue(&base, sid, "leak").await;

    let resp = client()
        .post(format!("{base}/api/v1/issues/{iid}/resolve"))
        .json(&json!({"operator_name": "dana", "reason": "decontaminated"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["active"], false);
    assert!(body["resolved_at"].is_string());

    // The resolve is recorded as an audit event with operator + reason.
    let audit: Value = client()
        .get(format!("{base}/api/v1/audit?operator_name=dana"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ev = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "resolved" && e["entity_type"] == "issue")
        .expect("resolved audit event present");
    assert_eq!(ev["reason"], "decontaminated");
    assert!(ev["new_value"].as_str().unwrap().contains("resolved_at"));
}

#[tokio::test]
async fn resolving_active_issue_allows_archive() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;
    for to in ["stored", "processing", "transferred"] {
        assert_eq!(update_status(&base, sid, to).await.status(), 200);
    }
    let iid = flag_issue(&base, sid, "leak").await;

    // Blocked while active.
    assert_eq!(update_status(&base, sid, "archived").await.status(), 409);

    // Resolve, then archive succeeds.
    assert_eq!(
        client()
            .post(format!("{base}/api/v1/issues/{iid}/resolve"))
            .json(&json!({"operator_name": "bob", "reason": "fixed"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(update_status(&base, sid, "archived").await.status(), 200);
}

#[tokio::test]
async fn issue_stats_report_full_risk_breakdown() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let s1 = register_sample(&base, bid, "S1", None).await;
    let s2 = register_sample(&base, bid, "S2", None).await;
    let _s3 = register_sample(&base, bid, "S3", None).await;

    // s1: two active issues of different types.
    flag_issue(&base, s1, "leak").await;
    flag_issue(&base, s1, "contamination").await;
    // s2: one issue, then resolved.
    let i_s2 = flag_issue(&base, s2, "leak").await;
    assert_eq!(
        client()
            .post(format!("{base}/api/v1/issues/{i_s2}/resolve"))
            .json(&json!({"operator_name": "bob", "reason": "ok"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    let stats: Value = client()
        .get(format!("{base}/api/v1/batches/{bid}/issue-stats"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stats["total_samples"], 3);
    assert_eq!(stats["total_issues"], 3); // 2 active on s1 + 1 resolved on s2
    assert_eq!(stats["active_issues"], 2);
    assert_eq!(stats["resolved_issues"], 1);
    assert_eq!(stats["samples_with_active_issues"], 1); // only s1
    assert_eq!(stats["archive_blocked_samples"], 1); // s1 not archived, has active
    assert_eq!(stats["active_by_type"]["leak"], 1);
    assert_eq!(stats["active_by_type"]["contamination"], 1);
    // resolved issue's type is not counted as active
    assert!(stats["active_by_type"].get("leak").is_some());
}

#[tokio::test]
async fn archive_blocked_count_drops_after_archiving() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;
    for to in ["stored", "processing", "transferred"] {
        assert_eq!(update_status(&base, sid, to).await.status(), 200);
    }
    let iid = flag_issue(&base, sid, "leak").await;

    let stats1: Value = client()
        .get(format!("{base}/api/v1/batches/{bid}/issue-stats"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stats1["archive_blocked_samples"], 1);

    // Resolve and archive; the sample is no longer archive-blocked.
    assert_eq!(
        client()
            .post(format!("{base}/api/v1/issues/{iid}/resolve"))
            .json(&json!({"operator_name": "bob", "reason": "fixed"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(update_status(&base, sid, "archived").await.status(), 200);

    let stats2: Value = client()
        .get(format!("{base}/api/v1/batches/{bid}/issue-stats"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stats2["archive_blocked_samples"], 0);
    assert_eq!(stats2["active_issues"], 0);
    assert_eq!(stats2["resolved_issues"], 1);
}

#[tokio::test]
async fn batch_issue_detail_lists_issues_with_sample_status() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let s1 = register_sample(&base, bid, "S1", None).await;
    let s2 = register_sample(&base, bid, "S2", None).await;
    assert_eq!(update_status(&base, s2, "stored").await.status(), 200);

    flag_issue(&base, s1, "leak").await;
    let i2 = flag_issue(&base, s2, "contamination").await;
    // resolve s2's issue so it appears with resolved_at + active=false
    assert_eq!(
        client()
            .post(format!("{base}/api/v1/issues/{i2}/resolve"))
            .json(&json!({"operator_name": "bob", "reason": "ok"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    let detail: Value = client()
        .get(format!("{base}/api/v1/batches/{bid}/issues"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let arr = detail.as_array().unwrap();
    assert_eq!(arr.len(), 2);

    let leak = arr.iter().find(|e| e["issue_type"] == "leak").unwrap();
    assert_eq!(leak["sample_code"], "S1");
    assert_eq!(leak["active"], true);
    assert_eq!(leak["current_status"], "collected");
    assert!(leak["created_at"].is_string());
    assert!(leak["resolved_at"].is_null());

    let cont = arr
        .iter()
        .find(|e| e["issue_type"] == "contamination")
        .unwrap();
    assert_eq!(cont["sample_code"], "S2");
    assert_eq!(cont["active"], false);
    assert_eq!(cont["current_status"], "stored");
    assert!(cont["resolved_at"].is_string());
}

#[tokio::test]
async fn batch_issue_detail_unknown_batch_returns_404() {
    let base = spawn_app().await;
    let resp = client()
        .get(format!("{base}/api/v1/batches/9999/issues"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 404);
}

// --- Consistency self-check (交付前漂移自检) ---------------------------------

/// Return the named check object from a /consistency/check response.
fn find_check<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("check {name} present"))
}

#[tokio::test]
async fn consistency_check_passes_on_clean_data() {
    let base = spawn_app().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let loc2 = create_location(&base, "SLOT2").await;

    // A sample that flows through the lifecycle and archives (releasing loc1).
    let s1 = register_sample(&base, bid, "S1", Some(loc1)).await;
    for to in ["stored", "processing", "transferred", "archived"] {
        assert_eq!(update_status(&base, s1, to).await.status(), 200);
    }
    // A sample that moves locations and has an active issue.
    let s2 = register_sample(&base, bid, "S2", Some(loc2)).await;
    assert_eq!(
        client()
            .put(format!("{base}/api/v1/samples/{s2}/location"))
            .json(&json!({"location_id": loc1, "operator_name": "bob", "reason": "m"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    flag_issue(&base, s2, "leak").await;
    // A bulk-imported sample.
    assert_eq!(
        client()
            .post(format!("{base}/api/v1/samples/bulk-import"))
            .json(&json!({
                "batch_id": bid, "operator_name": "imp",
                "samples": [{"sample_code": "I1", "sample_type": "blood"}]
            }))
            .send()
            .await
            .unwrap()
            .status(),
        201
    );

    let body: Value = client()
        .get(format!("{base}/api/v1/consistency/check"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(body["ok"], true, "expected clean data, got {body}");
    assert_eq!(body["total_issues"], 0);
    // All six checks are reported.
    let names: Vec<&str> = body["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    for expected in [
        "status_log_consistency",
        "location_conflict",
        "active_issue_missing_audit",
        "archived_still_occupying_location",
        "sample_missing_created_log",
        "location_move_missing_audit",
    ] {
        assert!(names.contains(&expected), "missing check {expected}");
    }
    // Every check reports zero issues on clean data.
    for c in body["checks"].as_array().unwrap() {
        assert_eq!(c["issue_count"], 0, "check {} not clean", c["name"]);
    }
}

#[tokio::test]
async fn consistency_check_detects_status_log_drift() {
    let (base, pool) = spawn_app_with_pool().await;
    let bid = create_batch(&base, "B1").await;
    let sid = register_sample(&base, bid, "S1", None).await;

    // Tamper: bump current_status without a matching status log.
    sqlx::query("UPDATE samples SET current_status = 'stored' WHERE id = ?")
        .bind(sid)
        .execute(&pool)
        .await
        .unwrap();

    let body: Value = client()
        .get(format!("{base}/api/v1/consistency/check"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(body["ok"], false);
    assert!(body["total_issues"].as_i64().unwrap() >= 1);
    let drift = find_check(&body, "status_log_consistency");
    assert_eq!(drift["issue_count"], 1);
    let issue = &drift["issues"][0];
    assert_eq!(issue["sample_code"], "S1");
    assert_eq!(issue["current_status"], "stored");
    assert_eq!(issue["last_log_status"], "collected");
}

#[tokio::test]
async fn consistency_check_detects_location_conflict() {
    let (base, pool) = spawn_app_with_pool().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let _s1 = register_sample(&base, bid, "S1", Some(loc1)).await;
    let s2 = register_sample(&base, bid, "S2", None).await;

    // The partial unique index normally prevents two active samples sharing a
    // slot. Drop it to simulate historical drift, then force the conflict.
    sqlx::query("DROP INDEX idx_active_location")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE samples SET location_id = ? WHERE id = ?")
        .bind(loc1)
        .bind(s2)
        .execute(&pool)
        .await
        .unwrap();

    let body: Value = client()
        .get(format!("{base}/api/v1/consistency/check"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], false);
    let conflict = find_check(&body, "location_conflict");
    assert_eq!(conflict["issue_count"], 1);
    assert_eq!(conflict["issues"][0]["location_id"], loc1);
    assert_eq!(conflict["issues"][0]["occupant_count"], 2);
}

#[tokio::test]
async fn consistency_check_detects_archived_still_occupying() {
    let (base, pool) = spawn_app_with_pool().await;
    let bid = create_batch(&base, "B1").await;
    let loc1 = create_location(&base, "SLOT1").await;
    let sid = register_sample(&base, bid, "S1", Some(loc1)).await;

    // Tamper: archive the sample directly but leave its location_id set, which
    // the normal archive path would have cleared. (The partial index excludes
    // archived rows, so this UPDATE is allowed.)
    sqlx::query("UPDATE samples SET current_status = 'archived' WHERE id = ?")
        .bind(sid)
        .execute(&pool)
        .await
        .unwrap();

    let body: Value = client()
        .get(format!("{base}/api/v1/consistency/check"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], false);
    let archived = find_check(&body, "archived_still_occupying_location");
    assert_eq!(archived["issue_count"], 1);
    assert_eq!(archived["issues"][0]["sample_code"], "S1");
    assert_eq!(archived["issues"][0]["location_id"], loc1);
}

#[tokio::test]
async fn consistency_check_response_is_snake_case() {
    let base = spawn_app().await;
    let body: Value = client()
        .get(format!("{base}/api/v1/consistency/check"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // Top-level keys.
    for key in ["ok", "total_issues", "checks"] {
        assert!(body.get(key).is_some(), "missing key {key}");
    }
    // Every check object uses snake_case keys.
    for c in body["checks"].as_array().unwrap() {
        let obj = c.as_object().unwrap();
        for key in obj.keys() {
            assert_eq!(key, &key.to_lowercase(), "key {key} not snake_case");
            assert!(!key.contains(' '), "key {key} contains space");
            assert!(
                !key.chars().any(|ch| ch.is_uppercase()),
                "key {key} has uppercase"
            );
        }
        assert!(obj.contains_key("name"));
        assert!(obj.contains_key("issue_count"));
        assert!(obj.contains_key("issues"));
    }
}




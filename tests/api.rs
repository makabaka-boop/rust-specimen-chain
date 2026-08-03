use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use sqlx::SqlitePool;

use rust_specimen_chain::db::init_memory_pool;
use rust_specimen_chain::repository;
use rust_specimen_chain::routes::build_router;

async fn app() -> axum::Router {
    let pool = init_memory_pool().await.expect("pool");
    build_router(pool)
}

async fn app_with_pool() -> (axum::Router, SqlitePool) {
    let pool = init_memory_pool().await.expect("pool");
    let router = build_router(pool.clone());
    (router, pool)
}

async fn json_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn get_request(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn create_batch(app: &axum::Router, code: &str) -> Value {
    let (status, body) = json_request(
        app,
        "POST",
        "/api/v1/batches",
        json!({
            "batch_code": code,
            "project_name": "GenomeStudy",
            "owner_name": "Alice",
            "remark": "first batch",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={:?}", body);
    body
}

async fn create_location(app: &axum::Router, area: &str, f: &str, s: &str, slot: &str) -> Value {
    let (status, body) = json_request(
        app,
        "POST",
        "/api/v1/locations",
        json!({
            "area": area,
            "freezer_code": f,
            "shelf_code": s,
            "slot_code": slot,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={:?}", body);
    body
}

#[tokio::test]
async fn create_batch_and_location() {
    let app = app().await;
    let batch = create_batch(&app, "B-001").await;
    assert_eq!(batch["batch_code"], "B-001");
    assert_eq!(batch["project_name"], "GenomeStudy");

    let loc = create_location(&app, "A", "F-1", "S-1", "SLOT-1").await;
    assert_eq!(loc["area"], "A");

    let (status, body) = json_request(
        &app,
        "POST",
        "/api/v1/batches",
        json!({
            "batch_code": "B-001",
            "project_name": "X",
            "owner_name": "Bob",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error_code"], "duplicate_resource");
}

#[tokio::test]
async fn register_sample_with_valid_status_and_location() {
    let app = app().await;
    let batch = create_batch(&app, "B-002").await;
    let loc = create_location(&app, "A", "F-1", "S-1", "SLOT-2").await;

    let (status, body) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "S-001",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={:?}", body);
    assert_eq!(body["current_status"], "stored");
    assert_eq!(body["location_id"], loc["id"]);
}

#[tokio::test]
async fn rejects_invalid_initial_status() {
    let app = app().await;
    let batch = create_batch(&app, "B-003").await;

    let (status, body) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "S-BAD",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "archived",
            "operator_name": "Alice",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error_code"], "invalid_initial_status");
}

#[tokio::test]
async fn rejects_empty_sample_type_on_import_and_rolls_back() {
    let app = app().await;
    let batch = create_batch(&app, "B-IMP-1").await;
    let loc = create_location(&app, "A", "F", "S", "1").await;

    let (status, body) = json_request(
        &app,
        "POST",
        "/api/v1/samples/import",
        json!({
            "batch_id": batch["id"],
            "operator_name": "Alice",
            "samples": [
                {"sample_code": "IMP-1", "sample_type": "blood", "initial_status": "collected", "location_id": null},
                {"sample_code": "IMP-2", "sample_type": "", "initial_status": "collected", "location_id": loc["id"]},
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={:?}", body);
    assert_eq!(body["error_code"], "empty_sample_type");

    let (_status, list) = get_request(
        &app,
        &format!("/api/v1/samples/by-batch/{}", batch["id"].as_i64().unwrap()),
    )
    .await;
    assert!(list.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn import_rejects_duplicate_code_in_same_batch() {
    let app = app().await;
    let batch = create_batch(&app, "B-IMP-2").await;

    let (status, _body) = json_request(
        &app,
        "POST",
        "/api/v1/samples/import",
        json!({
            "batch_id": batch["id"],
            "operator_name": "Alice",
            "samples": [
                {"sample_code": "DUP-1", "sample_type": "blood"},
                {"sample_code": "DUP-1", "sample_type": "tissue"},
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn import_rejects_invalid_location_and_rolls_back() {
    let app = app().await;
    let batch = create_batch(&app, "B-IMP-3").await;

    let (status, body) = json_request(
        &app,
        "POST",
        "/api/v1/samples/import",
        json!({
            "batch_id": batch["id"],
            "operator_name": "Alice",
            "samples": [
                {"sample_code": "LOC-1", "sample_type": "blood", "location_id": 999},
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={:?}", body);
    assert_eq!(body["error_code"], "invalid_location");
}

#[tokio::test]
async fn successful_import_creates_logs_and_audits() {
    let app = app().await;
    let batch = create_batch(&app, "B-IMP-OK").await;

    let (status, body) = json_request(
        &app,
        "POST",
        "/api/v1/samples/import",
        json!({
            "batch_id": batch["id"],
            "operator_name": "Alice",
            "samples": [
                {"sample_code": "OK-1", "sample_type": "blood"},
                {"sample_code": "OK-2", "sample_type": "tissue"},
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={:?}", body);
    assert_eq!(body["imported_count"], 2);

    let sample_id = body["sample_ids"][0].as_i64().unwrap();
    let (_s, logs) = get_request(&app, &format!("/api/v1/samples/{}/status-logs", sample_id)).await;
    assert_eq!(logs.as_array().unwrap().len(), 1);
    assert_eq!(logs[0]["action"], "created");

    let (_s, audits) = get_request(
        &app,
        &format!("/api/v1/audit-events?sample_id={}&operator_name=Alice", sample_id),
    )
    .await;
    assert!(!audits.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn state_machine_rejects_skipping_statuses() {
    let app = app().await;
    let batch = create_batch(&app, "B-SM").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "SM-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    let (status, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error_code"], "illegal_transition");
}

#[tokio::test]
async fn active_anomaly_blocks_archive() {
    let app = app().await;
    let batch = create_batch(&app, "B-ANOM").await;
    let loc = create_location(&app, "A", "F", "S", "A1").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "AN-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    let (_s, _anomaly) = json_request(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/anomalies", sid),
        json!({"issue_type": "leak", "description": "tube leaking", "operator_name": "Alice"}),
    )
    .await;

    for to in ["processing", "transferred", "stored"] {
        let _ = json_request(
            &app,
            "PUT",
            &format!("/api/v1/samples/{}/status", sid),
            json!({"to_status": to, "action": "move", "operator_name": "Alice"}),
        )
        .await;
    }

    let (status, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body={:?}", body);
    assert_eq!(body["error_code"], "active_anomaly_blocks_archive");
}

#[tokio::test]
async fn resolve_anomaly_allows_archive() {
    let app = app().await;
    let batch = create_batch(&app, "B-ANOM-OK").await;
    let loc = create_location(&app, "A", "F", "S", "A2").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "AN-2",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    let (_s, anomaly) = json_request(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/anomalies", sid),
        json!({"issue_type": "leak", "description": "tube leaking", "operator_name": "Alice"}),
    )
    .await;
    let aid = anomaly["id"].as_i64().unwrap();

    let (_s, _resolved) = json_request(
        &app,
        "POST",
        &format!("/api/v1/anomalies/{}/resolve", aid),
        json!({"operator_name": "Bob", "resolution_note": "fixed"}),
    )
    .await;

    for to in ["processing", "transferred"] {
        let (s, _) = json_request(
            &app,
            "PUT",
            &format!("/api/v1/samples/{}/status", sid),
            json!({"to_status": to, "action": "move", "operator_name": "Alice"}),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
    }

    let (s, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "body={:?}", body);
    assert_eq!(body["current_status"], "archived");
    assert!(body["location_id"].is_null());
}

#[tokio::test]
async fn location_occupancy_blocks_second_sample() {
    let app = app().await;
    let batch = create_batch(&app, "B-LOC").await;
    let loc = create_location(&app, "A", "F", "S", "L1").await;

    let (s1, _) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "LOC-S1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    assert_eq!(s1, StatusCode::CREATED);

    let (s2, body) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "LOC-S2",
            "batch_id": batch["id"],
            "sample_type": "tissue",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    assert_eq!(s2, StatusCode::CONFLICT, "body={:?}", body);
    assert_eq!(body["error_code"], "location_occupied");
}

#[tokio::test]
async fn archive_releases_location_and_allows_reuse() {
    let app = app().await;
    let batch = create_batch(&app, "B-LOC-REL").await;
    let loc = create_location(&app, "A", "F", "S", "REL1").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "REL-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    for to in ["processing", "transferred"] {
        let _ = json_request(
            &app,
            "PUT",
            &format!("/api/v1/samples/{}/status", sid),
            json!({"to_status": to, "action": "move", "operator_name": "Alice"}),
        )
        .await;
    }
    let (s, _) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (s2, body) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "REL-2",
            "batch_id": batch["id"],
            "sample_type": "tissue",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    assert_eq!(s2, StatusCode::CREATED, "body={:?}", body);
}

#[tokio::test]
async fn change_location_records_movements_and_filters_by_location() {
    let app = app().await;
    let batch = create_batch(&app, "B-MOVE").await;
    let loc1 = create_location(&app, "A", "F", "S", "M1").await;
    let loc2 = create_location(&app, "A", "F", "S", "M2").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "MOVE-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc1["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    let (s, _) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/location", sid),
        json!({"location_id": loc2["id"], "operator_name": "Bob", "reason": "transfer to shelf 2"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (_s, current) = get_request(
        &app,
        &format!("/api/v1/locations/{}/current-sample", loc2["id"].as_i64().unwrap()),
    )
    .await;
    assert_eq!(current["current_sample"]["sample_code"], "MOVE-1");
    assert_eq!(current["location"]["id"], loc2["id"]);
    let movements = current["recent_movements"].as_array().unwrap();
    assert!(!movements.is_empty());
    assert_eq!(movements[0]["sample_code"], "MOVE-1");
    assert_eq!(movements[0]["from_location_id"], loc1["id"]);
    assert_eq!(movements[0]["to_location_id"], loc2["id"]);
    assert_eq!(movements[0]["operator_name"], "Bob");
    assert_eq!(movements[0]["reason"], "transfer to shelf 2");

    let (_s, movements) = get_request(
        &app,
        &format!("/api/v1/locations/{}/movements", loc2["id"].as_i64().unwrap()),
    )
    .await;
    let arr = movements.as_array().unwrap();
    assert!(!arr.is_empty());
    assert_eq!(arr[0]["sample_code"], "MOVE-1");
}

#[tokio::test]
async fn filter_samples_by_status_and_batch() {
    let app = app().await;
    let batch = create_batch(&app, "B-FILT").await;

    for code in ["F-1", "F-2"] {
        let _ = json_request(
            &app,
            "POST",
            "/api/v1/samples",
            json!({
                "sample_code": code,
                "batch_id": batch["id"],
                "sample_type": "blood",
                "operator_name": "Alice",
            }),
        )
        .await;
    }

    let (_s, by_batch) = get_request(
        &app,
        &format!("/api/v1/samples/by-batch/{}", batch["id"].as_i64().unwrap()),
    )
    .await;
    assert_eq!(by_batch.as_array().unwrap().len(), 2);

    let (_s, by_status) = get_request(&app, "/api/v1/samples/by-status/collected").await;
    assert_eq!(by_status.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn batch_anomaly_stats_counts_active_and_resolved() {
    let app = app().await;
    let batch = create_batch(&app, "B-STAT").await;

    let (_s, s1) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "STAT-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = s1["id"].as_i64().unwrap();

    let (_s, anomaly) = json_request(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/anomalies", sid),
        json!({"issue_type": "temp", "description": "temp excursion", "operator_name": "Alice"}),
    )
    .await;
    let aid = anomaly["id"].as_i64().unwrap();

    let (_s, _) = json_request(
        &app,
        "POST",
        &format!("/api/v1/anomalies/{}/resolve", aid),
        json!({"operator_name": "Bob", "resolution_note": "fixed"}),
    )
    .await;

    let (_s, stats) = get_request(
        &app,
        &format!("/api/v1/batches/{}/anomaly-stats", batch["id"].as_i64().unwrap()),
    )
    .await;
    assert_eq!(stats["total_samples"], 1);
    assert_eq!(stats["samples_with_active_anomaly"], 0);
    assert_eq!(stats["archive_blocked_samples"], 0);
    assert_eq!(stats["resolved_anomalies"], 1);
    assert_eq!(stats["active_anomalies_by_issue_type"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn error_response_has_fixed_shape() {
    let app = app().await;
    let (_s, body) = get_request(&app, "/api/v1/batches/9999").await;
    assert!(body.is_object());
    assert!(body.get("error_code").is_some());
    assert!(body.get("message").is_some());
    assert!(body.get("details").is_some());
}

async fn create_stored_sample(app: &axum::Router, code: &str, loc: &Value) -> Value {
    let batch = create_batch(app, &format!("B-{}", code)).await;
    let (status, body) = json_request(
        app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": code,
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={:?}", body);
    body
}

#[tokio::test]
async fn illegal_status_jump_is_rejected() {
    let app = app().await;
    let batch = create_batch(&app, "B-JUMP").await;
    let loc = create_location(&app, "A", "F", "S", "JUMP").await;
    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "JUMP-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "collected",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    let (status, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error_code"], "illegal_transition");
}

#[tokio::test]
async fn archived_sample_cannot_change_location() {
    let app = app().await;
    let loc = create_location(&app, "A", "F", "S", "ARCH-LOCK").await;
    let loc2 = create_location(&app, "A", "F", "S", "ARCH-LOCK2").await;
    let sample = create_stored_sample(&app, "ARCH-LOCK-1", &loc).await;
    let sid = sample["id"].as_i64().unwrap();

    for to in ["processing", "transferred"] {
        let (s, _) = json_request(
            &app,
            "PUT",
            &format!("/api/v1/samples/{}/status", sid),
            json!({"to_status": to, "action": "move", "operator_name": "Alice"}),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
    }
    let (s, _) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (s, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/location", sid),
        json!({"location_id": loc2["id"], "operator_name": "Alice", "reason": "should fail"}),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "body={:?}", body);
    assert_eq!(body["error_code"], "archived_sample_locked");
}

#[tokio::test]
async fn archived_sample_cannot_add_active_anomaly() {
    let app = app().await;
    let loc = create_location(&app, "A", "F", "S", "ARCH-ANOM").await;
    let sample = create_stored_sample(&app, "ARCH-ANOM-1", &loc).await;
    let sid = sample["id"].as_i64().unwrap();

    for to in ["processing", "transferred"] {
        let _ = json_request(
            &app,
            "PUT",
            &format!("/api/v1/samples/{}/status", sid),
            json!({"to_status": to, "action": "move", "operator_name": "Alice"}),
        )
        .await;
    }
    let (s, _) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (s, body) = json_request(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/anomalies", sid),
        json!({"issue_type": "leak", "description": "late anomaly", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "body={:?}", body);
    assert_eq!(body["error_code"], "archived_sample_locked");
}

#[tokio::test]
async fn location_conflict_blocks_second_occupant() {
    let app = app().await;
    let loc = create_location(&app, "A", "F", "S", "CONF").await;
    let _s1 = create_stored_sample(&app, "CONF-1", &loc).await;
    let s2 = create_stored_sample(&app, "CONF-TMP", &create_location(&app, "B", "F", "S", "TMP").await).await;
    let sid2 = s2["id"].as_i64().unwrap();

    let (s, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/location", sid2),
        json!({"location_id": loc["id"], "operator_name": "Alice", "reason": "move to occupied slot"}),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "body={:?}", body);
    assert_eq!(body["error_code"], "location_occupied");
    assert_eq!(body["details"]["location_id"], loc["id"]);
}

#[tokio::test]
async fn archive_releases_slot_for_reuse() {
    let app = app().await;
    let loc = create_location(&app, "A", "F", "S", "RELEASE-NEW").await;
    let sample = create_stored_sample(&app, "REL-NEW-1", &loc).await;
    let sid = sample["id"].as_i64().unwrap();

    for to in ["processing", "transferred"] {
        let _ = json_request(
            &app,
            "PUT",
            &format!("/api/v1/samples/{}/status", sid),
            json!({"to_status": to, "action": "move", "operator_name": "Alice"}),
        )
        .await;
    }
    let (s, _) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (s, body) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "REL-NEW-2",
            "batch_id": sample["batch_id"],
            "sample_type": "tissue",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "body={:?}", body);
}

#[tokio::test]
async fn location_movements_are_sorted_newest_first() {
    let app = app().await;
    let loc_a = create_location(&app, "A", "F", "S", "ORDER-A").await;
    let loc_b = create_location(&app, "A", "F", "S", "ORDER-B").await;
    let sample = create_stored_sample(&app, "ORDER-1", &loc_a).await;
    let sid = sample["id"].as_i64().unwrap();

    let (s, _) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/location", sid),
        json!({"location_id": loc_b["id"], "operator_name": "Bob", "reason": "first move", "note": "m1"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/location", sid),
        json!({"location_id": null, "operator_name": "Carol", "reason": "second move", "note": "m2"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (_s, detail) = get_request(
        &app,
        &format!("/api/v1/locations/{}/current-sample", loc_b["id"].as_i64().unwrap()),
    )
    .await;
    let movements = detail["recent_movements"].as_array().unwrap();
    assert!(!movements.is_empty(), "movements should not be empty");
    let first = &movements[0];
    assert_eq!(first["to_location_id"], Value::Null);
    assert_eq!(first["operator_name"], "Carol");
    assert_eq!(first["reason"], "second move");

    let (_s, list) = get_request(
        &app,
        &format!("/api/v1/locations/{}/movements", loc_b["id"].as_i64().unwrap()),
    )
    .await;
    let arr = list.as_array().unwrap();
    assert!(arr.len() >= 2, "expected at least two movement log records");
    assert_eq!(arr[0]["operator_name"], "Carol");
    assert_eq!(arr[1]["operator_name"], "Bob");
}

#[tokio::test]
async fn status_update_rejects_when_current_status_diverges_from_last_log() {
    let (app, pool) = app_with_pool().await;
    let loc = create_location(&app, "A", "F", "S", "DIVERGE").await;
    let sample = create_stored_sample(&app, "DIVERGE-1", &loc).await;
    let sid = sample["id"].as_i64().unwrap();

    sqlx::query("UPDATE samples SET current_status = ? WHERE id = ?")
        .bind("processing")
        .bind(sid)
        .execute(&pool)
        .await
        .unwrap();

    let (s, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "transferred", "action": "transfer", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "body={:?}", body);
    assert_eq!(body["error_code"], "status_log_inconsistent");
    assert_eq!(body["details"]["current_status"], "processing");
    assert_eq!(body["details"]["last_log_to_status"], "stored");

    let sample_after = repository::get_sample_by_id(&pool, sid).await.unwrap();
    assert_eq!(sample_after.current_status, "processing");
}

#[tokio::test]
async fn duplicate_active_anomaly_same_issue_type_rejected() {
    let app = app().await;
    let batch = create_batch(&app, "B-DUP-ANOM").await;
    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "DUP-ANOM-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    for i in 1..=2 {
        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v1/samples/{}/anomalies", sid),
            json!({"issue_type": "leak", "description": format!("desc {}", i), "operator_name": "Alice"}),
        )
        .await;
        if i == 1 {
            assert_eq!(s, StatusCode::CREATED);
        } else {
            assert_eq!(s, StatusCode::CONFLICT);
        }
    }

    let (_s, anomaly) = json_request(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/anomalies", sid),
        json!({"issue_type": "leak", "description": "again", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(anomaly["error_code"], "duplicate_active_anomaly");
}

#[tokio::test]
async fn resolve_anomaly_writes_audit_and_requires_note() {
    let app = app().await;
    let batch = create_batch(&app, "B-RES-AUDIT").await;
    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "RES-AUDIT-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    let (_s, anomaly) = json_request(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/anomalies", sid),
        json!({"issue_type": "temp", "description": "excursion", "operator_name": "Alice"}),
    )
    .await;
    let aid = anomaly["id"].as_i64().unwrap();

    let (s, body) = json_request(
        &app,
        "POST",
        &format!("/api/v1/anomalies/{}/resolve", aid),
        json!({"operator_name": "Bob"}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "body={:?}", body);

    let (s, body) = json_request(
        &app,
        "POST",
        &format!("/api/v1/anomalies/{}/resolve", aid),
        json!({"operator_name": "Bob", "resolution_note": "tube replaced"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "body={:?}", body);
    assert_eq!(body["active"], 0);
    assert!(body["resolved_at"].is_string());

    let (_s, audits) = get_request(
        &app,
        &format!("/api/v1/audit-events?sample_id={}&operator_name=Bob", sid),
    )
    .await;
    let arr = audits.as_array().unwrap();
    let resolve_audit = arr
        .iter()
        .find(|a| a["action"] == "resolve_anomaly")
        .expect("resolve audit event");
    assert_eq!(resolve_audit["reason"], "tube replaced");
    let new_value = resolve_audit["new_value"].as_str().unwrap();
    assert!(new_value.contains("tube replaced"));
}

#[tokio::test]
async fn anomaly_stats_groups_by_issue_type_and_counts_blocked() {
    let app = app().await;
    let batch = create_batch(&app, "B-GROUP").await;

    let mut sample_ids = Vec::new();
    for code in ["GRP-1", "GRP-2", "GRP-3"] {
        let (_s, sample) = json_request(
            &app,
            "POST",
            "/api/v1/samples",
            json!({
                "sample_code": code,
                "batch_id": batch["id"],
                "sample_type": "blood",
                "operator_name": "Alice",
            }),
        )
        .await;
        sample_ids.push(sample["id"].as_i64().unwrap());
    }

    let anomalies = vec![
        (sample_ids[0], "leak", "d1"),
        (sample_ids[0], "temp", "d2"),
        (sample_ids[1], "leak", "d3"),
        (sample_ids[2], "label", "d4"),
    ];
    for (sid, issue, desc) in anomalies {
        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v1/samples/{}/anomalies", sid),
            json!({"issue_type": issue, "description": desc, "operator_name": "Alice"}),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
    }

    let (_s, stats) = get_request(
        &app,
        &format!("/api/v1/batches/{}/anomaly-stats", batch["id"].as_i64().unwrap()),
    )
    .await;
    assert_eq!(stats["total_samples"], 3);
    assert_eq!(stats["samples_with_active_anomaly"], 3);
    assert_eq!(stats["archive_blocked_samples"], 3);
    assert_eq!(stats["resolved_anomalies"], 0);

    let groups = stats["active_anomalies_by_issue_type"].as_array().unwrap();
    assert_eq!(groups.len(), 3);
    let by_type: std::collections::HashMap<_, _> = groups
        .iter()
        .map(|g| (g["issue_type"].as_str().unwrap().to_string(), g["count"].as_i64().unwrap()))
        .collect();
    assert_eq!(by_type.get("leak"), Some(&2));
    assert_eq!(by_type.get("temp"), Some(&1));
    assert_eq!(by_type.get("label"), Some(&1));

    let (_s, details) = get_request(
        &app,
        &format!("/api/v1/batches/{}/anomalies", batch["id"].as_i64().unwrap()),
    )
    .await;
    let arr = details.as_array().unwrap();
    assert_eq!(arr.len(), 4);
    for d in arr {
        assert!(d.get("sample_code").is_some());
        assert!(d.get("issue_type").is_some());
        assert!(d.get("description").is_some());
        assert!(d.get("created_at").is_some());
        assert!(d.get("resolved_at").is_some());
        assert!(d.get("current_status").is_some());
    }
}

#[tokio::test]
async fn resolving_anomaly_allows_archive_updates_stats() {
    let app = app().await;
    let loc = create_location(&app, "A", "F", "S", "RES-ARCH").await;
    let sample = create_stored_sample(&app, "RES-ARCH-1", &loc).await;
    let sid = sample["id"].as_i64().unwrap();

    let (_s, anomaly) = json_request(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/anomalies", sid),
        json!({"issue_type": "leak", "description": "leaking", "operator_name": "Alice"}),
    )
    .await;
    let aid = anomaly["id"].as_i64().unwrap();

    let (s, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(body["error_code"], "active_anomaly_blocks_archive");

    let (s, _) = json_request(
        &app,
        "POST",
        &format!("/api/v1/anomalies/{}/resolve", aid),
        json!({"operator_name": "Bob", "resolution_note": "fixed"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    for to in ["processing", "transferred"] {
        let (s, _) = json_request(
            &app,
            "PUT",
            &format!("/api/v1/samples/{}/status", sid),
            json!({"to_status": to, "action": "move", "operator_name": "Alice"}),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
    }
    let (s, body) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "body={:?}", body);
    assert_eq!(body["current_status"], "archived");
}

#[tokio::test]
async fn consistency_checks_pass_for_clean_data() {
    let app = app().await;
    let batch = create_batch(&app, "B-CLEAN").await;
    let loc = create_location(&app, "A", "F", "S", "CLEAN").await;

    let (_s, _sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "CLEAN-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;

    let (_s, report) = get_request(&app, "/api/v1/consistency-checks").await;
    assert_eq!(report["passed"], true);
    assert_eq!(report["total_issues"], 0);
    let checks = report["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 6);
    for c in checks {
        assert_eq!(c["passed"], true, "check={:?}", c);
        assert_eq!(c["issue_count"], 0);
        assert!(c["check_name"].is_string());
    }
}

#[tokio::test]
async fn consistency_checks_detect_inconsistent_state_and_snake_case() {
    let (app, pool) = app_with_pool().await;
    let batch = create_batch(&app, "B-DIRTY").await;
    let loc = create_location(&app, "A", "F", "S", "DIRTY").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "DIRTY-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    sqlx::query("UPDATE samples SET current_status = ? WHERE id = ?")
        .bind("processing")
        .bind(sid)
        .execute(&pool)
        .await
        .unwrap();

    let (_s, report) = get_request(&app, "/api/v1/consistency-checks").await;
    assert_eq!(report["passed"], false);
    assert!(report["total_issues"].as_i64().unwrap() > 0);

    let checks = report["checks"].as_array().unwrap();
    let names: Vec<&str> = checks.iter().map(|c| c["check_name"].as_str().unwrap()).collect();
    assert!(names.contains(&"status_log_consistency"));
    assert!(names.contains(&"location_conflicts"));
    assert!(names.contains(&"active_anomaly_missing_audit"));
    assert!(names.contains(&"archived_samples_release_location"));
    assert!(names.contains(&"missing_created_status_log"));
    assert!(names.contains(&"location_change_missing_audit"));

    let status_check = checks
        .iter()
        .find(|c| c["check_name"] == "status_log_consistency")
        .unwrap();
    assert_eq!(status_check["passed"], false);
    assert!(status_check["issue_count"].as_i64().unwrap() >= 1);
    let issue = &status_check["issues"].as_array().unwrap()[0];
    assert!(issue.get("sample_id").is_some());
    assert!(issue.get("sample_code").is_some());
    assert!(issue.get("description").is_some());
    assert!(issue.get("sampleId").is_none());
    assert!(issue.get("checkName").is_none());
}

#[tokio::test]
async fn consistency_checks_detect_archived_sample_still_occupying_location() {
    let (app, pool) = app_with_pool().await;
    let batch = create_batch(&app, "B-ARCH-DIRTY").await;
    let loc = create_location(&app, "A", "F", "S", "ARCH-DIRTY").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "ARCH-DIRTY-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    for to in ["processing", "transferred"] {
        let _ = json_request(
            &app,
            "PUT",
            &format!("/api/v1/samples/{}/status", sid),
            json!({"to_status": to, "action": "move", "operator_name": "Alice"}),
        )
        .await;
    }
    let _ = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/status", sid),
        json!({"to_status": "archived", "action": "archive", "operator_name": "Alice"}),
    )
    .await;

    sqlx::query("UPDATE samples SET location_id = ? WHERE id = ?")
        .bind(loc["id"].as_i64())
        .bind(sid)
        .execute(&pool)
        .await
        .unwrap();

    let (_s, report) = get_request(&app, "/api/v1/consistency-checks").await;
    let checks = report["checks"].as_array().unwrap();
    let check = checks
        .iter()
        .find(|c| c["check_name"] == "archived_samples_release_location")
        .unwrap();
    assert_eq!(check["passed"], false);
    assert_eq!(check["issue_count"], 1);
}

#[tokio::test]
async fn consistency_checks_detect_missing_audit_for_location_change() {
    let (app, pool) = app_with_pool().await;
    let batch = create_batch(&app, "B-LOC-DIRTY").await;
    let loc1 = create_location(&app, "A", "F", "S", "LD1").await;
    let loc2 = create_location(&app, "A", "F", "S", "LD2").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "LOC-DIRTY-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc1["id"],
            "operator_name": "Alice",
        }),
    )
    .await;
    let sid = sample["id"].as_i64().unwrap();

    let (_s, _) = json_request(
        &app,
        "PUT",
        &format!("/api/v1/samples/{}/location", sid),
        json!({"location_id": loc2["id"], "operator_name": "Bob", "reason": "move"}),
    )
    .await;

    sqlx::query(
        "DELETE FROM audit_events WHERE entity_type='sample' AND entity_id=? AND action='change_location'",
    )
    .bind(sid.to_string())
    .execute(&pool)
    .await
    .unwrap();

    let (_s, report) = get_request(&app, "/api/v1/consistency-checks").await;
    let checks = report["checks"].as_array().unwrap();
    let check = checks
        .iter()
        .find(|c| c["check_name"] == "location_change_missing_audit")
        .unwrap();
    assert_eq!(check["passed"], false);
    assert!(check["issue_count"].as_i64().unwrap() >= 1);
}

#[tokio::test]
async fn all_endpoints_keep_snake_case_fields() {
    let app = app().await;
    let batch = create_batch(&app, "B-CASE").await;
    let loc = create_location(&app, "A", "F", "S", "CASE").await;

    let (_s, sample) = json_request(
        &app,
        "POST",
        "/api/v1/samples",
        json!({
            "sample_code": "CASE-1",
            "batch_id": batch["id"],
            "sample_type": "blood",
            "initial_status": "stored",
            "location_id": loc["id"],
            "operator_name": "Alice",
        }),
    )
    .await;

    for (uri, must_have) in [
        (format!("/api/v1/batches/{}", batch["id"].as_i64().unwrap()), vec!["batch_code", "project_name", "owner_name", "created_at"]),
        (format!("/api/v1/samples/{}", sample["id"].as_i64().unwrap()), vec!["sample_code", "batch_id", "sample_type", "current_status", "location_id", "last_handled_at"]),
        (format!("/api/v1/locations/{}/current-sample", loc["id"].as_i64().unwrap()), vec!["current_sample", "recent_movements"]),
        (format!("/api/v1/batches/{}/anomaly-stats", batch["id"].as_i64().unwrap()), vec!["total_samples", "samples_with_active_anomaly", "resolved_anomalies", "archive_blocked_samples", "active_anomalies_by_issue_type"]),
        ("/api/v1/consistency-checks".to_string(), vec!["passed", "total_issues", "checks"]),
    ] {
        let (_s, body) = get_request(&app, &uri).await;
        for field in must_have {
            assert!(body.get(field).is_some(), "uri={} missing {}", uri, field);
            if field.contains('_') {
                let camel: String = field.split('_').enumerate().map(|(i, p)| if i == 0 { p.to_string() } else {
                    let mut c = p.chars();
                    match c.next() {
                        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                        None => String::new(),
                    }
                }).collect();
                assert!(body.get(&camel).is_none(), "uri={} should not contain camelCase {}", uri, camel);
            }
        }
    }
}

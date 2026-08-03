mod common;

use common::TestApp;
use serde_json::json;

#[tokio::test]
async fn test_create_batch_and_list() {
    let app = TestApp::spawn().await;

    let resp = app
        .create_batch("B001", "Genome Project", "Alice")
        .await;
    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["batch_code"], "B001");
    assert_eq!(body["project_name"], "Genome Project");
    assert_eq!(body["owner_name"], "Alice");
    assert!(body["id"].is_number());

    let resp = app
        .client
        .get(app.url("/api/v1/batches"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let list: serde_json::Value = resp.json().await.unwrap();
    assert!(list.is_array());
    assert_eq!(list.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn test_duplicate_batch_code_conflict() {
    let app = TestApp::spawn().await;
    app.create_batch("DUP", "P1", "A").await;
    let resp = app.create_batch("DUP", "P2", "B").await;
    assert_eq!(resp.status(), 409);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "CONFLICT");
    assert!(body["message"].as_str().unwrap().contains("already exists"));
}

#[tokio::test]
async fn test_create_location() {
    let app = TestApp::spawn().await;
    let resp = app.create_location("A1", "FZ-1", "SH-1", "SL-1").await;
    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["area"], "A1");
    assert_eq!(body["freezer_code"], "FZ-1");
}

#[tokio::test]
async fn test_register_sample_success() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("B1", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let loc: serde_json::Value = app.create_location("A", "F", "S", "L").await.json().await.unwrap();
    let loc_id = loc["id"].as_i64().unwrap();

    let resp = app.register_sample("S1", batch_id, "blood", Some(loc_id)).await;
    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["sample_code"], "S1");
    assert_eq!(body["current_status"], "collected");
    assert_eq!(body["location_id"], loc_id);
}

#[tokio::test]
async fn test_register_sample_invalid_location() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("B1", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();

    let resp = app.register_sample("S1", batch_id, "blood", Some(9999)).await;
    assert_eq!(resp.status(), 400);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "VALIDATION_ERROR");
}

#[tokio::test]
async fn test_location_occupancy_conflict() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("B1", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let loc: serde_json::Value = app.create_location("A", "F", "S", "L").await.json().await.unwrap();
    let loc_id = loc["id"].as_i64().unwrap();

    let r1 = app.register_sample("S1", batch_id, "blood", Some(loc_id)).await;
    assert_eq!(r1.status(), 201);

    let r2 = app.register_sample("S2", batch_id, "tissue", Some(loc_id)).await;
    assert_eq!(r2.status(), 409);
    let body: serde_json::Value = r2.json().await.unwrap();
    assert_eq!(body["error_code"], "LOCATION_OCCUPIED");
}

#[tokio::test]
async fn test_bulk_import_success() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("B1", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let l1: serde_json::Value = app.create_location("A", "F", "S", "1").await.json().await.unwrap();
    let l2: serde_json::Value = app.create_location("A", "F", "S", "2").await.json().await.unwrap();

    let resp = app
        .client
        .post(app.url("/api/v1/samples/bulk-import"))
        .json(&json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [
                {"sample_code": "BS1", "sample_type": "blood", "location_id": l1["id"]},
                {"sample_code": "BS2", "sample_type": "tissue", "location_id": l2["id"]},
                {"sample_code": "BS3", "sample_type": "dna", "location_id": null},
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["imported_count"], 3);
    assert_eq!(body["sample_ids"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn test_bulk_import_rollback_on_duplicate() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("B1", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();

    app.register_sample("EXISTING", batch_id, "blood", None).await;

    let resp = app
        .client
        .post(app.url("/api/v1/samples/bulk-import"))
        .json(&json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [
                {"sample_code": "NEW1", "sample_type": "blood", "location_id": null},
                {"sample_code": "EXISTING", "sample_type": "tissue", "location_id": null},
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);

    let samples: Vec<serde_json::Value> = app
        .client
        .get(app.url(&format!("/api/v1/samples/by-batch/{}", batch_id)))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(samples.len(), 1);
}

#[tokio::test]
async fn test_bulk_import_rollback_on_empty_sample_type() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("B1", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();

    let resp = app
        .client
        .post(app.url("/api/v1/samples/bulk-import"))
        .json(&json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [
                {"sample_code": "NEW1", "sample_type": "blood", "location_id": null},
                {"sample_code": "NEW2", "sample_type": "", "location_id": null},
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
}

#[tokio::test]
async fn test_status_transition_valid() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    let resp = update_status(&app, sample_id, "stored", "store").await;
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["current_status"], "stored");

    let resp = update_status(&app, sample_id, "processing", "process").await;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.json::<serde_json::Value>().await.unwrap()["current_status"], "processing");
}

#[tokio::test]
async fn test_status_transition_skip_fails() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    let resp = update_status(&app, sample_id, "processing", "skip").await;
    assert_eq!(resp.status(), 422);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "INVALID_STATE_TRANSITION");
}

#[tokio::test]
async fn test_archive_blocked_by_active_anomaly() {
    let app = TestApp::spawn().await;
    let sample = setup_fully_processed_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    let resp = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "contamination",
            "description": "suspected contamination",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);

    let resp = update_status(&app, sample_id, "archived", "archive").await;
    assert_eq!(resp.status(), 423);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "ANOMALY_BLOCKED");
}

#[tokio::test]
async fn test_archive_after_anomaly_resolved() {
    let app = TestApp::spawn().await;
    let sample = setup_fully_processed_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    let anomaly: serde_json::Value = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "label",
            "description": "label mismatch",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let anomaly_id = anomaly["id"].as_i64().unwrap();

    let resolve = app
        .client
        .post(app.url(&format!("/api/v1/anomalies/{}/resolve", anomaly_id)))
        .json(&json!({"operator_name": "qc", "resolution_note": "label corrected and verified"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resolve.status(), 200);

    let resp = update_status(&app, sample_id, "archived", "archive").await;
    assert_eq!(resp.status(), 200);
}

#[tokio::test]
async fn test_sample_status_log() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    update_status(&app, sample_id, "stored", "store").await;

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/samples/{}/logs", sample_id)))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let logs: Vec<serde_json::Value> = resp.json().await.unwrap();
    assert!(logs.len() >= 2);
    assert_eq!(logs[0]["to_status"], "collected");
    assert_eq!(logs[1]["to_status"], "stored");
}

#[tokio::test]
async fn test_change_location() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();
    let old_loc = sample["location_id"].as_i64().unwrap();

    let l2: serde_json::Value = app.create_location("B", "F2", "S2", "L2").await.json().await.unwrap();
    let new_loc = l2["id"].as_i64().unwrap();

    let resp = app
        .client
        .put(app.url(&format!("/api/v1/samples/{}/location", sample_id)))
        .json(&json!({
            "target_location_id": new_loc,
            "operator_name": "mover"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.json::<serde_json::Value>().await.unwrap()["location_id"], new_loc);

    let another = app.register_sample("S2", sample["batch_id"].as_i64().unwrap(), "x", Some(old_loc)).await;
    assert_eq!(another.status(), 201);
}

#[tokio::test]
async fn test_location_move_records() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();
    let loc_id = sample["location_id"].as_i64().unwrap();

    let l2: serde_json::Value = app.create_location("B", "F2", "S2", "L2").await.json().await.unwrap();
    let new_loc = l2["id"].as_i64().unwrap();

    app.client
        .put(app.url(&format!("/api/v1/samples/{}/location", sample_id)))
        .json(&json!({"target_location_id": new_loc, "operator_name": "mover"}))
        .send()
        .await
        .unwrap();

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/locations/{}/move-records", loc_id)))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let records: Vec<serde_json::Value> = resp.json().await.unwrap();
    assert!(!records.is_empty());
}

#[tokio::test]
async fn test_query_samples_by_batch_and_status() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("BQ", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    app.register_sample("Q1", batch_id, "blood", None).await;
    app.register_sample("Q2", batch_id, "tissue", None).await;

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/samples/by-batch/{}", batch_id)))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let list: Vec<serde_json::Value> = resp.json().await.unwrap();
    assert_eq!(list.len(), 2);

    let resp = app
        .client
        .get(app.url("/api/v1/samples/by-status/collected"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let list: Vec<serde_json::Value> = resp.json().await.unwrap();
    assert_eq!(list.len(), 2);
}

#[tokio::test]
async fn test_audit_events_query() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("BA", "P", "Alice").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let sample: serde_json::Value = app.register_sample("A1", batch_id, "blood", None).await.json().await.unwrap();
    let sample_id = sample["id"].as_i64().unwrap();

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/audit-events?sample_id={}", sample_id)))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let events: Vec<serde_json::Value> = resp.json().await.unwrap();
    assert!(!events.is_empty());

    let resp = app
        .client
        .get(app.url("/api/v1/audit-events?operator_name=tester"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let events: Vec<serde_json::Value> = resp.json().await.unwrap();
    assert!(events.iter().all(|e| e["operator_name"] == "tester"));
}

#[tokio::test]
async fn test_batch_anomaly_stats() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("BS", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let sample: serde_json::Value = app.register_sample("ST1", batch_id, "blood", None).await.json().await.unwrap();
    let sample_id = sample["id"].as_i64().unwrap();

    app.client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "temp",
            "description": "temperature excursion",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap();

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/batches/{}/stats", batch_id)))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let stats: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(stats["total_samples"], 1);
    assert_eq!(stats["active_anomalies"], 1);
    assert_eq!(stats["resolved_anomalies"], 0);
    assert_eq!(stats["anomalous_samples"], 1);
    assert_eq!(stats["archive_blocked_samples"], 0);
    assert_eq!(stats["active_by_issue_type"]["temp"], 1);
}

#[tokio::test]
async fn test_duplicate_active_anomaly_same_issue_type_rejected() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    let r1 = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "contamination",
            "description": "first report",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), 201);

    let r2 = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "contamination",
            "description": "duplicate report",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), 409);
    let body: serde_json::Value = r2.json().await.unwrap();
    assert_eq!(body["error_code"], "CONFLICT");

    let r3 = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "label",
            "description": "different issue type is allowed",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), 201);
}

#[tokio::test]
async fn test_same_issue_type_allowed_after_resolved() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    let a1: serde_json::Value = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "temp",
            "description": "excursion",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let anomaly_id = a1["id"].as_i64().unwrap();

    let resolve = app
        .client
        .post(app.url(&format!("/api/v1/anomalies/{}/resolve", anomaly_id)))
        .json(&json!({"operator_name": "qc", "resolution_note": "temperature restored"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resolve.status(), 200);

    let a2 = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "temp",
            "description": "new excursion after resolution",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(a2.status(), 201);
}

#[tokio::test]
async fn test_resolve_anomaly_requires_note() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    let a1: serde_json::Value = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "temp",
            "description": "excursion",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let anomaly_id = a1["id"].as_i64().unwrap();

    let resolve = app
        .client
        .post(app.url(&format!("/api/v1/anomalies/{}/resolve", anomaly_id)))
        .json(&json!({"operator_name": "qc"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resolve.status(), 400);
    let body: serde_json::Value = resolve.json().await.unwrap();
    assert_eq!(body["error_code"], "VALIDATION_ERROR");

    let resolve_blank = app
        .client
        .post(app.url(&format!("/api/v1/anomalies/{}/resolve", anomaly_id)))
        .json(&json!({"operator_name": "qc", "resolution_note": "   "}))
        .send()
        .await
        .unwrap();
    assert_eq!(resolve_blank.status(), 400);
}

#[tokio::test]
async fn test_resolve_anomaly_writes_audit_event() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    let a1: serde_json::Value = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": sample_id,
            "issue_type": "temp",
            "description": "excursion",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let anomaly_id = a1["id"].as_i64().unwrap();

    app.client
        .post(app.url(&format!("/api/v1/anomalies/{}/resolve", anomaly_id)))
        .json(&json!({"operator_name": "qc", "resolution_note": "fixed and verified"}))
        .send()
        .await
        .unwrap();

    let resp = app
        .client
        .get(app.url("/api/v1/audit-events?operator_name=qc"))
        .send()
        .await
        .unwrap();
    let events: Vec<serde_json::Value> = resp.json().await.unwrap();
    let resolve_events: Vec<_> = events
        .iter()
        .filter(|e| e["action"] == "resolve" && e["entity_id"] == anomaly_id)
        .collect();
    assert_eq!(resolve_events.len(), 1, "should have one resolve audit event");
    let ev = &resolve_events[0];
    assert_eq!(ev["entity_type"], "anomaly");
    assert_eq!(ev["entity_id"], anomaly_id);
    assert_eq!(ev["reason"], "fixed and verified");
}

#[tokio::test]
async fn test_batch_anomaly_stats_grouping_and_blocked() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("BG", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();

    let l1: serde_json::Value = app.create_location("G1", "F", "S", "1").await.json().await.unwrap();
    let l2: serde_json::Value = app.create_location("G2", "F", "S", "2").await.json().await.unwrap();
    let s1: serde_json::Value = app.register_sample("G1", batch_id, "blood", Some(l1["id"].as_i64().unwrap())).await.json().await.unwrap();
    let s2: serde_json::Value = app.register_sample("G2", batch_id, "tissue", Some(l2["id"].as_i64().unwrap())).await.json().await.unwrap();
    let sid1 = s1["id"].as_i64().unwrap();
    let sid2 = s2["id"].as_i64().unwrap();

    for status in ["stored", "processing", "transferred"] {
        update_status(&app, sid1, status, "advance").await;
    }

    app.client.post(app.url("/api/v1/anomalies"))
        .json(&json!({"sample_id": sid1, "issue_type": "contamination", "description": "d1", "operator_name": "qc"}))
        .send().await.unwrap();
    app.client.post(app.url("/api/v1/anomalies"))
        .json(&json!({"sample_id": sid2, "issue_type": "contamination", "description": "d2", "operator_name": "qc"}))
        .send().await.unwrap();
    app.client.post(app.url("/api/v1/anomalies"))
        .json(&json!({"sample_id": sid2, "issue_type": "label", "description": "d3", "operator_name": "qc"}))
        .send().await.unwrap();

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/batches/{}/stats", batch_id)))
        .send()
        .await
        .unwrap();
    let stats: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(stats["total_samples"], 2);
    assert_eq!(stats["anomalous_samples"], 2);
    assert_eq!(stats["active_anomalies"], 3);
    assert_eq!(stats["resolved_anomalies"], 0);
    assert_eq!(stats["archive_blocked_samples"], 1, "only sid1 is transferred and blocked");
    assert_eq!(stats["active_by_issue_type"]["contamination"], 2);
    assert_eq!(stats["active_by_issue_type"]["label"], 1);
}

#[tokio::test]
async fn test_list_anomalies_by_batch() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("BA", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let s: serde_json::Value = app.register_sample("BA1", batch_id, "blood", None).await.json().await.unwrap();
    let sid = s["id"].as_i64().unwrap();

    let a: serde_json::Value = app.client.post(app.url("/api/v1/anomalies"))
        .json(&json!({"sample_id": sid, "issue_type": "temp", "description": "excursion", "operator_name": "qc"}))
        .send().await.unwrap().json().await.unwrap();
    let aid = a["id"].as_i64().unwrap();
    app.client.post(app.url(&format!("/api/v1/anomalies/{}/resolve", aid)))
        .json(&json!({"operator_name": "qc", "resolution_note": "resolved note"}))
        .send().await.unwrap();

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/batches/{}/anomalies", batch_id)))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let details: Vec<serde_json::Value> = resp.json().await.unwrap();
    assert_eq!(details.len(), 1);
    let d = &details[0];
    assert_eq!(d["sample_code"], "BA1");
    assert_eq!(d["issue_type"], "temp");
    assert_eq!(d["description"], "excursion");
    assert_eq!(d["current_status"], "collected");
    assert!(d["created_at"].is_string());
    assert!(d["resolved_at"].is_string(), "resolved anomaly should have resolved_at");
    assert_eq!(d["active"], false);
}

#[tokio::test]
async fn test_error_response_format() {
    let app = TestApp::spawn().await;
    let resp = app
        .client
        .get(app.url("/api/v1/samples/99999"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 404);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert!(body.get("error_code").is_some());
    assert!(body.get("message").is_some());
    assert!(body.get("details").is_some());
}

#[tokio::test]
async fn test_consistency_check_all_pass_on_clean_data() {
    let app = TestApp::spawn().await;
    let sample = setup_fully_processed_sample(&app).await;
    let _ = sample;

    let resp = app
        .client
        .get(app.url("/api/v1/consistency/check"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let report: serde_json::Value = resp.json().await.unwrap();

    assert_eq!(report["total_checks"], 6);
    assert_eq!(report["failed_checks"], 0);
    assert_eq!(report["passed_checks"], 6);
    assert_eq!(report["total_issues"], 0);
    assert!(report["checked_at"].is_string());

    let checks = report["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 6);
    for c in checks {
        assert_eq!(c["passed"], true);
        assert_eq!(c["issue_count"], 0);
        assert!(c["issues"].as_array().unwrap().is_empty());
        assert!(c["check_name"].is_string());
        assert!(c["description"].is_string());
    }

    let check_names: Vec<&str> = checks.iter().map(|c| c["check_name"].as_str().unwrap()).collect();
    assert!(check_names.contains(&"state_log_consistency"));
    assert!(check_names.contains(&"location_conflicts"));
    assert!(check_names.contains(&"active_anomaly_audit"));
    assert!(check_names.contains(&"archived_location_release"));
    assert!(check_names.contains(&"created_log_presence"));
    assert!(check_names.contains(&"location_move_audit"));
}

#[tokio::test]
async fn test_consistency_check_detects_state_mismatch() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    sqlx::query("UPDATE samples SET current_status = 'processing' WHERE id = ?")
        .bind(sample_id)
        .execute(&app.pool)
        .await
        .unwrap();

    let resp = app
        .client
        .get(app.url("/api/v1/consistency/check"))
        .send()
        .await
        .unwrap();
    let report: serde_json::Value = resp.json().await.unwrap();

    assert!(report["failed_checks"].as_i64().unwrap() >= 1);
    let state_check = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["check_name"] == "state_log_consistency")
        .unwrap();
    assert_eq!(state_check["passed"], false);
    assert_eq!(state_check["issue_count"], 1);
    let issue = &state_check["issues"][0];
    assert_eq!(issue["sample_id"], sample_id);
    assert_eq!(issue["current_status"], "processing");
}

#[tokio::test]
async fn test_consistency_check_detects_archived_occupying_location() {
    let app = TestApp::spawn().await;
    let sample = setup_fully_archived_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();

    sqlx::query("UPDATE samples SET location_id = 1 WHERE id = ?")
        .bind(sample_id)
        .execute(&app.pool)
        .await
        .unwrap();

    let resp = app
        .client
        .get(app.url("/api/v1/consistency/check"))
        .send()
        .await
        .unwrap();
    let report: serde_json::Value = resp.json().await.unwrap();

    let arch_check = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["check_name"] == "archived_location_release")
        .unwrap();
    assert_eq!(arch_check["passed"], false);
    assert_eq!(arch_check["issue_count"], 1);
}

#[tokio::test]
async fn test_consistency_check_uses_snake_case_fields() {
    let app = TestApp::spawn().await;
    setup_sample(&app).await;

    let resp = app
        .client
        .get(app.url("/api/v1/consistency/check"))
        .send()
        .await
        .unwrap();
    let report: serde_json::Value = resp.json().await.unwrap();

    let top_keys: Vec<&str> = report.as_object().unwrap().keys().map(|s| s.as_str()).collect();
    for key in &["checked_at", "total_checks", "passed_checks", "failed_checks", "total_issues", "checks"] {
        assert!(top_keys.contains(key), "missing snake_case field: {}", key);
    }

    let check = &report["checks"][0];
    let check_keys: Vec<&str> = check.as_object().unwrap().keys().map(|s| s.as_str()).collect();
    for key in &["check_name", "description", "passed", "issue_count", "issues"] {
        assert!(check_keys.contains(key), "missing snake_case field in check: {}", key);
    }
}

#[tokio::test]
async fn test_illegal_status_transitions() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let id = sample["id"].as_i64().unwrap();

    let cases = vec![
        ("processing", "collected -> processing skips stored"),
        ("transferred", "collected -> transferred skips two"),
        ("archived", "collected -> archived skips three"),
    ];
    for (target, desc) in cases {
        let resp = update_status(&app, id, target, "skip").await;
        assert_eq!(resp.status(), 422, "{}", desc);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["error_code"], "INVALID_STATE_TRANSITION");
    }

    update_status(&app, id, "stored", "store").await;
    let resp = update_status(&app, id, "transferred", "skip").await;
    assert_eq!(resp.status(), 422);

    update_status(&app, id, "processing", "process").await;
    let resp = update_status(&app, id, "archived", "skip").await;
    assert_eq!(resp.status(), 422);
}

#[tokio::test]
async fn test_status_log_inconsistency_blocks_update() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let id = sample["id"].as_i64().unwrap();

    sqlx::query("UPDATE samples SET current_status = 'processing' WHERE id = ?")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();

    let resp = update_status(&app, id, "stored", "revert").await;
    assert_eq!(resp.status(), 409);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "STATE_INCONSISTENT");
    assert!(body["message"].as_str().unwrap().contains("does not match"));
    assert!(body["details"]["info"].as_str().unwrap().contains("processing"));
}

#[tokio::test]
async fn test_archived_sample_cannot_change_location() {
    let app = TestApp::spawn().await;
    let sample = setup_fully_archived_sample(&app).await;
    let id = sample["id"].as_i64().unwrap();

    let l2: serde_json::Value = app.create_location("Z", "FZ", "SH", "SL").await.json().await.unwrap();
    let new_loc = l2["id"].as_i64().unwrap();

    let resp = app
        .client
        .put(app.url(&format!("/api/v1/samples/{}/location", id)))
        .json(&json!({
            "target_location_id": new_loc,
            "operator_name": "mover",
            "note": "should fail"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 423);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "ARCHIVED_IMMUTABLE");
}

#[tokio::test]
async fn test_archived_sample_cannot_add_anomaly() {
    let app = TestApp::spawn().await;
    let sample = setup_fully_archived_sample(&app).await;
    let id = sample["id"].as_i64().unwrap();

    let resp = app
        .client
        .post(app.url("/api/v1/anomalies"))
        .json(&json!({
            "sample_id": id,
            "issue_type": "contamination",
            "description": "should be blocked",
            "operator_name": "qc"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 423);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "ARCHIVED_IMMUTABLE");
}

#[tokio::test]
async fn test_archive_releases_location() {
    let app = TestApp::spawn().await;
    let sample = setup_fully_processed_sample(&app).await;
    let id = sample["id"].as_i64().unwrap();
    let old_loc = sample["location_id"].as_i64().unwrap();
    let batch_id = sample["batch_id"].as_i64().unwrap();

    let resp = update_status(&app, id, "archived", "archive").await;
    assert_eq!(resp.status(), 200);

    let resp = app.register_sample("REPLACEMENT", batch_id, "tissue", Some(old_loc)).await;
    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["location_id"], old_loc);
}

#[tokio::test]
async fn test_location_conflict_on_change() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("LC", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let l1: serde_json::Value = app.create_location("A", "F1", "S1", "L1").await.json().await.unwrap();
    let l2: serde_json::Value = app.create_location("B", "F2", "S2", "L2").await.json().await.unwrap();
    let loc1 = l1["id"].as_i64().unwrap();
    let loc2 = l2["id"].as_i64().unwrap();

    let s1: serde_json::Value = app.register_sample("LC1", batch_id, "blood", Some(loc1)).await.json().await.unwrap();
    let _s2: serde_json::Value = app.register_sample("LC2", batch_id, "tissue", Some(loc2)).await.json().await.unwrap();

    let resp = app
        .client
        .put(app.url(&format!("/api/v1/samples/{}/location", s1["id"].as_i64().unwrap())))
        .json(&json!({
            "target_location_id": loc2,
            "operator_name": "mover"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 409);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error_code"], "LOCATION_OCCUPIED");
}

#[tokio::test]
async fn test_location_detail_returns_sample_and_audit_events() {
    let app = TestApp::spawn().await;
    let sample = setup_sample(&app).await;
    let sample_id = sample["id"].as_i64().unwrap();
    let loc_id = sample["location_id"].as_i64().unwrap();

    let l2: serde_json::Value = app.create_location("B", "F2", "S2", "L2").await.json().await.unwrap();
    let new_loc = l2["id"].as_i64().unwrap();

    app.client
        .put(app.url(&format!("/api/v1/samples/{}/location", sample_id)))
        .json(&json!({"target_location_id": new_loc, "operator_name": "mover", "note": "relocate"}))
        .send()
        .await
        .unwrap();

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/locations/{}/current-sample", loc_id)))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();

    assert!(body["location"].is_object());
    assert!(body["current_sample"].is_null(), "old location should have no current sample after move out");
    let events = body["recent_move_audit_events"].as_array().unwrap();
    assert!(!events.is_empty(), "should have move audit events for old location");

    let resp2 = app
        .client
        .get(app.url(&format!("/api/v1/locations/{}/current-sample", new_loc)))
        .send()
        .await
        .unwrap();
    let body2: serde_json::Value = resp2.json().await.unwrap();
    assert!(body2["current_sample"].is_object(), "new location should have the moved sample");
    assert_eq!(body2["current_sample"]["sample_code"], "S1");
    let events2 = body2["recent_move_audit_events"].as_array().unwrap();
    assert!(events2.iter().any(|e| e["action"] == "move_in"));
}

#[tokio::test]
async fn test_move_audit_events_ordering_and_content() {
    let app = TestApp::spawn().await;
    let batch: serde_json::Value = app.create_batch("MO", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let l1: serde_json::Value = app.create_location("M1", "F", "S", "1").await.json().await.unwrap();
    let l2: serde_json::Value = app.create_location("M2", "F", "S", "2").await.json().await.unwrap();
    let l3: serde_json::Value = app.create_location("M3", "F", "S", "3").await.json().await.unwrap();
    let loc1 = l1["id"].as_i64().unwrap();
    let loc2 = l2["id"].as_i64().unwrap();
    let loc3 = l3["id"].as_i64().unwrap();

    let s: serde_json::Value = app.register_sample("MO1", batch_id, "blood", Some(loc1)).await.json().await.unwrap();
    let sid = s["id"].as_i64().unwrap();

    for target in [loc2, loc3] {
        app.client
            .put(app.url(&format!("/api/v1/samples/{}/location", sid)))
            .json(&json!({"target_location_id": target, "operator_name": "mover", "note": "transfer"}))
            .send()
            .await
            .unwrap();
    }

    let resp = app
        .client
        .get(app.url(&format!("/api/v1/audit-events?sample_id={}", sid)))
        .send()
        .await
        .unwrap();
    let events: Vec<serde_json::Value> = resp.json().await.unwrap();

    let move_outs: Vec<_> = events.iter().filter(|e| e["action"] == "move_out").collect();
    let move_ins: Vec<_> = events.iter().filter(|e| e["action"] == "move_in").collect();
    assert!(move_outs.len() >= 2, "should have at least 2 move_out events");
    assert!(move_ins.len() >= 3, "should have at least 3 move_in events (register + 2 changes)");

    for e in &move_ins {
        let new_val = e["new_value"].as_str().unwrap();
        assert!(new_val.contains("new_location_id"), "move_in new_value should contain new_location_id");
    }
    for e in &move_outs {
        let old_val = e["old_value"].as_str().unwrap();
        assert!(old_val.contains("old_location_id"), "move_out old_value should contain old_location_id");
    }

    let ids: Vec<i64> = events.iter().map(|e| e["id"].as_i64().unwrap()).collect();
    let mut sorted = ids.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(ids, sorted, "audit events should be returned in descending id order");
}

#[tokio::test]
async fn test_archived_terminal_no_further_transition() {
    let app = TestApp::spawn().await;
    let sample = setup_fully_archived_sample(&app).await;
    let id = sample["id"].as_i64().unwrap();

    let resp = update_status(&app, id, "transferred", "unarchive").await;
    assert_eq!(resp.status(), 422);
    assert_eq!(
        resp.json::<serde_json::Value>().await.unwrap()["error_code"],
        "INVALID_STATE_TRANSITION"
    );
}

async fn setup_sample(app: &TestApp) -> serde_json::Value {
    let batch: serde_json::Value = app.create_batch("B", "P", "O").await.json().await.unwrap();
    let batch_id = batch["id"].as_i64().unwrap();
    let loc: serde_json::Value = app.create_location("A", "F", "S", "L").await.json().await.unwrap();
    let loc_id = loc["id"].as_i64().unwrap();
    app.register_sample("S1", batch_id, "blood", Some(loc_id)).await.json().await.unwrap()
}

async fn setup_fully_processed_sample(app: &TestApp) -> serde_json::Value {
    let mut sample = setup_sample(app).await;
    let id = sample["id"].as_i64().unwrap();
    for (status, action) in [("stored", "store"), ("processing", "process"), ("transferred", "transfer")] {
        let resp = update_status(app, id, status, action).await;
        assert_eq!(resp.status(), 200);
        sample = resp.json().await.unwrap();
    }
    sample
}

async fn setup_fully_archived_sample(app: &TestApp) -> serde_json::Value {
    let sample = setup_fully_processed_sample(app).await;
    let id = sample["id"].as_i64().unwrap();
    let resp = update_status(app, id, "archived", "archive").await;
    assert_eq!(resp.status(), 200);
    resp.json().await.unwrap()
}

async fn update_status(app: &TestApp, sample_id: i64, to: &str, action: &str) -> reqwest::Response {
    app.client
        .put(app.url(&format!("/api/v1/samples/{}/status", sample_id)))
        .json(&json!({
            "to_status": to,
            "action": action,
            "operator_name": "tester",
        }))
        .send()
        .await
        .unwrap()
}

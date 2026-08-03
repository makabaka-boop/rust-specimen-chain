//! 集成测试：通过内存 SQLite 构建完整路由，覆盖批次、位置、样本登记、
//! 批量导入事务回滚、状态机流转、位置占用、异常阻断、审计与统计接口。

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use rust_specimen_chain::{build_app, db};
use serde_json::{json, Value};
use tower::ServiceExt;

// ---------- 测试辅助 ----------

async fn test_app() -> Router {
    test_app_with_pool().await.0
}

/// 返回路由与连接池（测试需要直接篡改数据时使用，如模拟状态日志不一致）。
async fn test_app_with_pool() -> (Router, sqlx::SqlitePool) {
    let pool = db::create_pool_bounded("sqlite::memory:", 1)
        .await
        .expect("create test pool");
    db::run_migrations(&pool).await.expect("run migrations");
    (build_app(pool.clone()), pool)
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let body_str = body.map(|b| b.to_string()).unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body_str))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("response is valid json")
    };
    (status, value)
}

fn assert_error_shape(body: &Value, code: &str) {
    assert_eq!(body["error_code"], code, "unexpected error body: {body}");
    assert!(body["message"].is_string(), "message missing: {body}");
    assert!(body["details"].is_object(), "details missing: {body}");
}

async fn create_batch(app: &Router, code: &str) -> Value {
    let (status, body) = call(
        app,
        "POST",
        "/api/v1/batches",
        Some(json!({
            "batch_code": code,
            "project_name": "proj",
            "owner_name": "owner",
            "remark": "r",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create batch failed: {body}");
    body
}

async fn create_location(app: &Router, slot: &str) -> Value {
    let (status, body) = call(
        app,
        "POST",
        "/api/v1/locations",
        Some(json!({
            "area": "A1",
            "freezer_code": "F01",
            "shelf_code": "S01",
            "slot_code": slot,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create location failed: {body}");
    body
}

async fn register_sample(app: &Router, code: &str, batch_id: i64, location_id: Option<i64>) -> Value {
    let (status, body) = call(
        app,
        "POST",
        "/api/v1/samples",
        Some(json!({
            "sample_code": code,
            "batch_id": batch_id,
            "sample_type": "blood",
            "location_id": location_id,
            "operator_name": "alice",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "register sample failed: {body}");
    body
}

async fn advance_status(app: &Router, sample_id: i64, to: &str) -> (StatusCode, Value) {
    call(
        app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/status"),
        Some(json!({
            "to_status": to,
            "operator_name": "bob",
        })),
    )
    .await
}

// ---------- 批次 / 位置 ----------

#[tokio::test]
async fn create_batch_and_duplicate_conflict() {
    let app = test_app().await;

    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/batches",
        Some(json!({
            "batch_code": "B-001",
            "project_name": "proj",
            "owner_name": "owner",
            "remark": "r",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["batch_code"], "B-001");
    assert_eq!(body["project_name"], "proj");
    assert_eq!(body["owner_name"], "owner");
    assert_eq!(body["remark"], "r");
    assert!(body["created_at"].is_string());

    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/batches",
        Some(json!({
            "batch_code": "B-001",
            "project_name": "proj2",
            "owner_name": "owner2",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "BATCH_CODE_EXISTS");
}

#[tokio::test]
async fn batch_validation_error_shape() {
    let app = test_app().await;

    // 必填字段为空
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/batches",
        Some(json!({
            "batch_code": "B-002",
            "project_name": "  ",
            "owner_name": "owner",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "VALIDATION_ERROR");
    assert_eq!(body["details"]["field"], "project_name");

    // 请求体非法 JSON / 缺字段
    let (status, body) = call(&app, "POST", "/api/v1/batches", Some(json!({"batch_code": 1}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "VALIDATION_ERROR");
}

#[tokio::test]
async fn create_location_and_duplicate_conflict() {
    let app = test_app().await;
    let loc = create_location(&app, "L01").await;
    assert_eq!(loc["area"], "A1");
    assert_eq!(loc["freezer_code"], "F01");
    assert_eq!(loc["shelf_code"], "S01");
    assert_eq!(loc["slot_code"], "L01");

    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/locations",
        Some(json!({
            "area": "A1",
            "freezer_code": "F01",
            "shelf_code": "S01",
            "slot_code": "L01",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "LOCATION_EXISTS");

    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/locations",
        Some(json!({"area": "", "freezer_code": "F", "shelf_code": "S", "slot_code": "X"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "VALIDATION_ERROR");
}

// ---------- 样本登记与位置占用 ----------

#[tokio::test]
async fn register_sample_and_location_occupancy() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-100").await;
    let loc = create_location(&app, "L01").await;
    let batch_id = batch["id"].as_i64().unwrap();
    let loc_id = loc["id"].as_i64().unwrap();

    let sample = register_sample(&app, "S-001", batch_id, Some(loc_id)).await;
    assert_eq!(sample["current_status"], "collected");
    assert_eq!(sample["location_id"], loc_id);
    assert!(sample["last_handled_at"].is_string());

    // 登记时写入 created 状态日志
    let sample_id = sample["id"].as_i64().unwrap();
    let (_, logs) = call(&app, "GET", &format!("/api/v1/samples/{sample_id}/logs"), None).await;
    assert_eq!(logs["logs"].as_array().unwrap().len(), 1);
    assert_eq!(logs["logs"][0]["action"], "created");
    assert_eq!(logs["logs"][0]["to_status"], "collected");
    assert_eq!(logs["logs"][0]["to_location_id"], loc_id);

    // 同一位置再放一个未归档样本 -> 409
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples",
        Some(json!({
            "sample_code": "S-002",
            "batch_id": batch_id,
            "sample_type": "blood",
            "location_id": loc_id,
            "operator_name": "alice",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "LOCATION_OCCUPIED");
    assert_eq!(body["details"]["occupying_sample_code"], "S-001");

    // 样本编号重复 -> 409
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples",
        Some(json!({
            "sample_code": "S-001",
            "batch_id": batch_id,
            "sample_type": "blood",
            "operator_name": "alice",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "SAMPLE_CODE_EXISTS");

    // 批次不存在 -> 404
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples",
        Some(json!({
            "sample_code": "S-003",
            "batch_id": 9999,
            "sample_type": "blood",
            "operator_name": "alice",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "BATCH_NOT_FOUND");

    // 位置不存在 -> 404
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples",
        Some(json!({
            "sample_code": "S-004",
            "batch_id": batch_id,
            "sample_type": "blood",
            "location_id": 9999,
            "operator_name": "alice",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "LOCATION_NOT_FOUND");
}

// ---------- 状态机 ----------

#[tokio::test]
async fn status_transition_rules() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-200").await;
    let loc = create_location(&app, "L01").await;
    let sample = register_sample(
        &app,
        "S-100",
        batch["id"].as_i64().unwrap(),
        Some(loc["id"].as_i64().unwrap()),
    )
    .await;
    let sample_id = sample["id"].as_i64().unwrap();

    // 不能跳过关键状态
    let (status, body) = advance_status(&app, sample_id, "processing").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "INVALID_STATUS_TRANSITION");
    assert_eq!(body["details"]["from_status"], "collected");
    assert_eq!(body["details"]["to_status"], "processing");
    assert_eq!(body["details"]["allowed_next"], "stored");

    // 未知状态
    let (status, body) = advance_status(&app, sample_id, "destroyed").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "INVALID_STATUS");

    // 顺序流转
    for to in ["stored", "processing", "transferred"] {
        let (status, body) = advance_status(&app, sample_id, to).await;
        assert_eq!(status, StatusCode::OK, "transition to {to} failed: {body}");
        assert_eq!(body["current_status"], to);
    }

    // 归档：释放位置
    let (status, body) = advance_status(&app, sample_id, "archived").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["current_status"], "archived");
    assert!(body["location_id"].is_null());

    // 终态不能再流转
    let (status, body) = advance_status(&app, sample_id, "stored").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "INVALID_STATUS_TRANSITION");

    // 已归档样本不能变更位置
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/location"),
        Some(json!({"location_id": loc["id"], "operator_name": "bob", "reason": "尝试搬移"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "SAMPLE_ARCHIVED");

    // 归档后位置被释放，新样本可以占用同一位置
    let another = register_sample(
        &app,
        "S-101",
        batch["id"].as_i64().unwrap(),
        Some(loc["id"].as_i64().unwrap()),
    )
    .await;
    assert_eq!(another["location_id"], loc["id"]);
}

// ---------- 异常阻断归档 ----------

#[tokio::test]
async fn active_issue_blocks_archive_until_resolved() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-300").await;
    let sample = register_sample(&app, "S-200", batch["id"].as_i64().unwrap(), None).await;
    let sample_id = sample["id"].as_i64().unwrap();
    for to in ["stored", "processing", "transferred"] {
        let (status, _) = advance_status(&app, sample_id, to).await;
        assert_eq!(status, StatusCode::OK);
    }

    // 新增异常标记
    let (status, issue) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/issues"),
        Some(json!({
            "issue_type": "contamination",
            "description": "suspected contamination",
            "operator_name": "carol",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(issue["active"], true);
    let issue_id = issue["id"].as_i64().unwrap();

    // 存在 active 异常 -> 不能归档
    let (status, body) = advance_status(&app, sample_id, "archived").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "ACTIVE_ISSUE_BLOCK");
    assert_eq!(body["details"]["active_issues"], 1);

    // 解除异常
    let (status, resolved) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{issue_id}/resolve"),
        Some(json!({"operator_name": "carol", "reason": "retest passed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resolved["active"], false);
    assert!(resolved["resolved_at"].is_string());

    // 重复解除 -> 409
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{issue_id}/resolve"),
        Some(json!({"operator_name": "carol", "reason": "重复解除"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "ISSUE_ALREADY_RESOLVED");

    // 解除后可以归档
    let (status, _) = advance_status(&app, sample_id, "archived").await;
    assert_eq!(status, StatusCode::OK);
}

// ---------- 位置变更与迁入迁出历史 ----------

#[tokio::test]
async fn location_change_and_history() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-400").await;
    let loc1 = create_location(&app, "L01").await;
    let loc2 = create_location(&app, "L02").await;
    let sample = register_sample(
        &app,
        "S-300",
        batch["id"].as_i64().unwrap(),
        Some(loc1["id"].as_i64().unwrap()),
    )
    .await;
    let sample_id = sample["id"].as_i64().unwrap();

    // 变更位置 L01 -> L02
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/location"),
        Some(json!({
            "location_id": loc2["id"],
            "operator_name": "dave",
            "note": "move to backup freezer",
            "reason": "转移至备用冰箱",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["location_id"], loc2["id"]);

    // 变更到同一位置 -> 400
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/location"),
        Some(json!({"location_id": loc2["id"], "operator_name": "dave", "reason": "重复操作"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "VALIDATION_ERROR");

    // L01 历史：登记迁入 + 变更迁出（倒序，迁出在前）
    let (_, history1) = call(
        &app,
        "GET",
        &format!("/api/v1/locations/{}/history", loc1["id"]),
        None,
    )
    .await;
    let records1 = history1["records"].as_array().unwrap();
    assert_eq!(records1.len(), 2);
    assert_eq!(records1[0]["direction"], "move_out");
    assert_eq!(records1[0]["other_location_id"], loc2["id"]);
    assert_eq!(records1[0]["operator_name"], "dave");
    assert_eq!(records1[1]["direction"], "move_in");
    assert_eq!(records1[1]["action"], "created");

    // L02 历史：迁入
    let (_, history2) = call(
        &app,
        "GET",
        &format!("/api/v1/locations/{}/history", loc2["id"]),
        None,
    )
    .await;
    let records2 = history2["records"].as_array().unwrap();
    assert_eq!(records2.len(), 1);
    assert_eq!(records2[0]["direction"], "move_in");
    assert_eq!(records2[0]["other_location_id"], loc1["id"]);
    assert_eq!(records2[0]["sample_code"], "S-300");

    // 位置当前样本查询
    let (_, current) = call(
        &app,
        "GET",
        &format!("/api/v1/locations/{}/current_sample", loc2["id"]),
        None,
    )
    .await;
    assert_eq!(current["sample"]["sample_code"], "S-300");
    let (_, empty) = call(
        &app,
        "GET",
        &format!("/api/v1/locations/{}/current_sample", loc1["id"]),
        None,
    )
    .await;
    assert!(empty["sample"].is_null());
}

// ---------- 批量导入（事务） ----------

#[tokio::test]
async fn import_samples_success_writes_logs_and_audits() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-500").await;
    let loc = create_location(&app, "L01").await;

    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch["id"],
            "operator_name": "importer",
            "samples": [
                {"sample_code": "IMP-001", "sample_type": "tissue", "location_id": loc["id"]},
                {"sample_code": "IMP-002", "sample_type": "tissue"},
                {"sample_code": "IMP-003", "sample_type": "plasma", "initial_status": "stored"},
            ],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["imported"], 3);
    let samples = body["samples"].as_array().unwrap();
    assert_eq!(samples[0]["current_status"], "collected");
    assert_eq!(samples[2]["current_status"], "stored");

    // 每个样本都有 created 日志与审计事件
    for sample in samples {
        let sid = sample["id"].as_i64().unwrap();
        let (_, logs) = call(&app, "GET", &format!("/api/v1/samples/{sid}/logs"), None).await;
        let logs = logs["logs"].as_array().unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0]["action"], "created");
        assert_eq!(logs[0]["operator_name"], "importer");

        let (_, audits) = call(&app, "GET", &format!("/api/v1/samples/{sid}/audits"), None).await;
        let audits = audits["audits"].as_array().unwrap();
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0]["action"], "created");
        assert_eq!(audits[0]["operator_name"], "importer");
    }

    // 批次查询能查到 3 个样本
    let (_, batch_samples) = call(
        &app,
        "GET",
        &format!("/api/v1/batches/{}/samples", batch["id"]),
        None,
    )
    .await;
    assert_eq!(batch_samples["count"], 3);
}

#[tokio::test]
async fn import_rolls_back_on_duplicate_code() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-501").await;
    register_sample(&app, "IMP-EXISTS", batch["id"].as_i64().unwrap(), None).await;

    // 第 2 项编号已存在 -> 整批回滚
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch["id"],
            "operator_name": "importer",
            "samples": [
                {"sample_code": "IMP-OK-1", "sample_type": "tissue"},
                {"sample_code": "IMP-EXISTS", "sample_type": "tissue"},
                {"sample_code": "IMP-OK-2", "sample_type": "tissue"},
            ],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "SAMPLE_CODE_EXISTS");
    assert_eq!(body["details"]["index"], 1);

    // 回滚验证：批内仍只有最初 1 个样本
    let (_, all) = call(&app, "GET", "/api/v1/samples", None).await;
    assert_eq!(all["count"], 1);

    // 载荷内重复编号同样回滚
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch["id"],
            "operator_name": "importer",
            "samples": [
                {"sample_code": "DUP-1", "sample_type": "tissue"},
                {"sample_code": "DUP-1", "sample_type": "tissue"},
            ],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "SAMPLE_CODE_EXISTS");
    let (_, all) = call(&app, "GET", "/api/v1/samples", None).await;
    assert_eq!(all["count"], 1);
}

#[tokio::test]
async fn import_rolls_back_on_invalid_inputs() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-502").await;
    let loc = create_location(&app, "L01").await;
    let batch_id = batch["id"].as_i64().unwrap();

    // 初始状态非法（archived 不能作为初始状态）
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [{"sample_code": "X-1", "sample_type": "tissue", "initial_status": "archived"}],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "INVALID_STATUS");
    assert_eq!(body["details"]["index"], 0);

    // 样本类型为空
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [{"sample_code": "X-2", "sample_type": "  "}],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "VALIDATION_ERROR");
    assert_eq!(body["details"]["field"], "sample_type");

    // 位置不存在
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [{"sample_code": "X-3", "sample_type": "tissue", "location_id": 9999}],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "LOCATION_NOT_FOUND");

    // 载荷内两个样本抢同一位置
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [
                {"sample_code": "X-4", "sample_type": "tissue", "location_id": loc["id"]},
                {"sample_code": "X-5", "sample_type": "tissue", "location_id": loc["id"]},
            ],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "LOCATION_OCCUPIED");

    // 全部回滚：没有任何样本落库
    let (_, all) = call(&app, "GET", "/api/v1/samples", None).await;
    assert_eq!(all["count"], 0);

    // 批次不存在 -> 404
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": 9999,
            "operator_name": "importer",
            "samples": [{"sample_code": "X-6", "sample_type": "tissue"}],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "BATCH_NOT_FOUND");
}

// ---------- 查询接口 ----------

#[tokio::test]
async fn query_samples_by_batch_and_status() {
    let app = test_app().await;
    let batch1 = create_batch(&app, "B-600").await;
    let batch2 = create_batch(&app, "B-601").await;
    let s1 = register_sample(&app, "Q-1", batch1["id"].as_i64().unwrap(), None).await;
    register_sample(&app, "Q-2", batch1["id"].as_i64().unwrap(), None).await;
    register_sample(&app, "Q-3", batch2["id"].as_i64().unwrap(), None).await;
    let (status, _) = advance_status(&app, s1["id"].as_i64().unwrap(), "stored").await;
    assert_eq!(status, StatusCode::OK);

    // 按批次
    let (_, body) = call(&app, "GET", &format!("/api/v1/batches/{}/samples", batch1["id"]), None).await;
    assert_eq!(body["count"], 2);
    assert_eq!(body["batch"]["batch_code"], "B-600");

    // 按状态
    let (_, body) = call(&app, "GET", "/api/v1/samples?status=stored", None).await;
    assert_eq!(body["count"], 1);
    assert_eq!(body["samples"][0]["sample_code"], "Q-1");

    let (_, body) = call(&app, "GET", "/api/v1/samples?status=collected", None).await;
    assert_eq!(body["count"], 2);

    // 非法状态筛选
    let (status, body) = call(&app, "GET", "/api/v1/samples?status=nope", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "INVALID_STATUS");
}

#[tokio::test]
async fn sample_logs_cover_full_lifecycle() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-700").await;
    let loc1 = create_location(&app, "L01").await;
    let loc2 = create_location(&app, "L02").await;
    let sample = register_sample(
        &app,
        "L-1",
        batch["id"].as_i64().unwrap(),
        Some(loc1["id"].as_i64().unwrap()),
    )
    .await;
    let sample_id = sample["id"].as_i64().unwrap();
    call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/location"),
        Some(json!({"location_id": loc2["id"], "operator_name": "dave", "reason": "调整位置"})),
    )
    .await;
    for to in ["stored", "processing", "transferred", "archived"] {
        let (status, _) = advance_status(&app, sample_id, to).await;
        assert_eq!(status, StatusCode::OK);
    }

    let (_, body) = call(&app, "GET", &format!("/api/v1/samples/{sample_id}/logs"), None).await;
    let logs = body["logs"].as_array().unwrap();
    assert_eq!(logs.len(), 6);
    assert_eq!(logs[0]["action"], "created");
    assert!(logs[0]["from_status"].is_null());
    assert_eq!(logs[1]["action"], "location_change");
    assert_eq!(logs[1]["from_location_id"], loc1["id"]);
    assert_eq!(logs[1]["to_location_id"], loc2["id"]);
    assert_eq!(logs[2]["from_status"], "collected");
    assert_eq!(logs[2]["to_status"], "stored");
    // 归档日志：位置释放
    let last = logs.last().unwrap();
    assert_eq!(last["to_status"], "archived");
    assert_eq!(last["from_location_id"], loc2["id"]);
    assert!(last["to_location_id"].is_null());
}

#[tokio::test]
async fn audit_query_by_sample_and_operator() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-800").await;
    let sample = register_sample(&app, "A-1", batch["id"].as_i64().unwrap(), None).await;
    let sample_id = sample["id"].as_i64().unwrap();
    advance_status(&app, sample_id, "stored").await; // operator bob

    // 全部审计：alice 登记 + bob 状态更新
    let (_, body) = call(&app, "GET", &format!("/api/v1/samples/{sample_id}/audits"), None).await;
    assert_eq!(body["count"], 2);

    // 按操作者过滤
    let (_, body) = call(
        &app,
        "GET",
        &format!("/api/v1/samples/{sample_id}/audits?operator_name=bob"),
        None,
    )
    .await;
    assert_eq!(body["count"], 1);
    let audit = &body["audits"][0];
    assert_eq!(audit["entity_type"], "sample");
    assert_eq!(audit["entity_id"], sample_id);
    assert_eq!(audit["action"], "status_update");
    assert_eq!(audit["operator_name"], "bob");
    assert!(audit["old_value"].as_str().unwrap().contains("collected"));
    assert!(audit["new_value"].as_str().unwrap().contains("stored"));

    let (_, body) = call(
        &app,
        "GET",
        &format!("/api/v1/samples/{sample_id}/audits?operator_name=nobody"),
        None,
    )
    .await;
    assert_eq!(body["count"], 0);
}

#[tokio::test]
async fn batch_issue_stats() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-900").await;
    let batch_id = batch["id"].as_i64().unwrap();
    let s1 = register_sample(&app, "ST-1", batch_id, None).await;
    let s2 = register_sample(&app, "ST-2", batch_id, None).await;
    register_sample(&app, "ST-3", batch_id, None).await;

    for (sample, issue_type) in [
        (&s1, "contamination"),
        (&s1, "temperature"),
        (&s2, "contamination"),
    ] {
        let (status, _) = call(
            &app,
            "POST",
            &format!("/api/v1/samples/{}/issues", sample["id"]),
            Some(json!({"issue_type": issue_type, "operator_name": "carol"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    // 解除 s2 的异常
    let (status, issue) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/issues", s2["id"]),
        Some(json!({"issue_type": "mislabel", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{}/resolve", issue["id"]),
        Some(json!({"operator_name": "carol", "reason": "重新贴标完成"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 初始无样本处于 transferred，阻断数为 0
    let (_, stats) = call(&app, "GET", &format!("/api/v1/batches/{batch_id}/issue_stats"), None).await;
    assert_eq!(stats["batch_id"], batch_id);
    assert_eq!(stats["total_samples"], 3);
    assert_eq!(stats["samples_with_active_issues"], 2);
    assert_eq!(stats["active_issues"], 3);
    assert_eq!(stats["resolved_issues"], 1);
    assert_eq!(stats["archival_blocked_samples"], 0);
    assert_eq!(stats["active_by_type"]["contamination"], 2);
    assert_eq!(stats["active_by_type"]["temperature"], 1);

    // s1 流转到 transferred（下一步即归档）但被 active 异常阻断
    let s1_id = s1["id"].as_i64().unwrap();
    for to in ["stored", "processing", "transferred"] {
        let (status, _) = advance_status(&app, s1_id, to).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, body) = advance_status(&app, s1_id, "archived").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "ACTIVE_ISSUE_BLOCK");

    let (_, stats) = call(&app, "GET", &format!("/api/v1/batches/{batch_id}/issue_stats"), None).await;
    assert_eq!(stats["archival_blocked_samples"], 1);
    // s2 仍在 collected，不计入阻断数
    assert_eq!(stats["samples_with_active_issues"], 2);
}

// ---------- 404 与错误格式 ----------

#[tokio::test]
async fn not_found_and_unknown_route() {
    let app = test_app().await;

    let (status, body) = call(&app, "GET", "/api/v1/samples/9999/logs", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "SAMPLE_NOT_FOUND");

    let (status, body) = call(&app, "GET", "/api/v1/batches/9999/samples", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "BATCH_NOT_FOUND");

    let (status, body) = call(&app, "GET", "/api/v1/locations/9999/history", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "LOCATION_NOT_FOUND");

    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/issues/9999/resolve",
        Some(json!({"operator_name": "x", "reason": "测试"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "ISSUE_NOT_FOUND");

    // 未知路由也返回统一错误格式
    let (status, body) = call(&app, "GET", "/api/v1/unknown", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "NOT_FOUND");
}

// ---------- 状态与日志一致性 ----------

#[tokio::test]
async fn status_update_rejected_when_log_mismatch() {
    let (app, pool) = test_app_with_pool().await;
    let batch = create_batch(&app, "B-901").await;
    let sample = register_sample(&app, "M-1", batch["id"].as_i64().unwrap(), None).await;
    let sample_id = sample["id"].as_i64().unwrap();

    // 直接篡改 samples 表，使 current_status 与最后一条状态日志（created -> collected）不一致
    sqlx::query("UPDATE samples SET current_status = 'stored' WHERE id = ?")
        .bind(sample_id)
        .execute(&pool)
        .await
        .unwrap();

    // 即使 stored -> processing 本身是合法流转，也因历史不一致被拒绝
    let (status, body) = advance_status(&app, sample_id, "processing").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "STATUS_LOG_MISMATCH");
    assert_eq!(body["details"]["current_status"], "stored");
    assert_eq!(body["details"]["last_log_status"], "collected");

    // 拒绝后状态与日志均未变化
    let (_, logs) = call(&app, "GET", &format!("/api/v1/samples/{sample_id}/logs"), None).await;
    assert_eq!(logs["logs"].as_array().unwrap().len(), 1);
    let (_, list) = call(&app, "GET", "/api/v1/samples?status=stored", None).await;
    assert_eq!(list["count"], 1);
}

// ---------- 归档样本的边界 ----------

#[tokio::test]
async fn archived_sample_rejects_new_issue() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-902").await;
    let sample = register_sample(&app, "AR-1", batch["id"].as_i64().unwrap(), None).await;
    let sample_id = sample["id"].as_i64().unwrap();
    for to in ["stored", "processing", "transferred", "archived"] {
        let (status, _) = advance_status(&app, sample_id, to).await;
        assert_eq!(status, StatusCode::OK);
    }

    // 归档后禁止新增 active 异常
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/issues"),
        Some(json!({"issue_type": "破损", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "SAMPLE_ARCHIVED");

    // 批次异常统计不受影响（仍为 0）
    let (_, stats) = call(
        &app,
        "GET",
        &format!("/api/v1/batches/{}/issue_stats", batch["id"]),
        None,
    )
    .await;
    assert_eq!(stats["active_issues"], 0);
}

// ---------- 位置变更审计内容 ----------

#[tokio::test]
async fn location_change_audit_contains_old_new_operator_reason() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-903").await;
    let loc1 = create_location(&app, "L01").await;
    let loc2 = create_location(&app, "L02").await;
    let sample = register_sample(
        &app,
        "AU-1",
        batch["id"].as_i64().unwrap(),
        Some(loc1["id"].as_i64().unwrap()),
    )
    .await;
    let sample_id = sample["id"].as_i64().unwrap();

    // 缺少变更原因 -> 400
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/location"),
        Some(json!({"location_id": loc2["id"], "operator_name": "dave"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "VALIDATION_ERROR");
    assert_eq!(body["details"]["field"], "reason");

    // 正常变更
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/location"),
        Some(json!({
            "location_id": loc2["id"],
            "operator_name": "dave",
            "reason": "转移至备用冰箱",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 样本维度审计：包含旧位置、新位置、操作者、变更原因
    let (_, body) = call(&app, "GET", &format!("/api/v1/samples/{sample_id}/audits"), None).await;
    let audits = body["audits"].as_array().unwrap();
    let audit = audits
        .iter()
        .find(|a| a["action"] == "location_change")
        .expect("location_change audit exists");
    assert_eq!(audit["operator_name"], "dave");
    assert_eq!(audit["reason"], "转移至备用冰箱");
    assert_eq!(
        audit["old_value"].as_str().unwrap(),
        json!({"location_id": loc1["id"]}).to_string()
    );
    assert_eq!(
        audit["new_value"].as_str().unwrap(),
        json!({"location_id": loc2["id"]}).to_string()
    );
}

// ---------- 位置迁入迁出审计事件（排序） ----------

#[tokio::test]
async fn current_sample_includes_recent_move_audits_ordered() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-904").await;
    let loc1 = create_location(&app, "L01").await;
    let loc2 = create_location(&app, "L02").await;
    let loc1_id = loc1["id"].as_i64().unwrap();
    let loc2_id = loc2["id"].as_i64().unwrap();
    let sample = register_sample(&app, "MV-1", batch["id"].as_i64().unwrap(), Some(loc1_id)).await;
    let sample_id = sample["id"].as_i64().unwrap();

    // loc1: move_in（登记）
    // loc1 -> loc2: loc1 move_out, loc2 move_in
    call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/location"),
        Some(json!({"location_id": loc2_id, "operator_name": "dave", "reason": "第一次转移"})),
    )
    .await;
    // loc2 -> loc1: loc2 move_out, loc1 move_in
    call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/location"),
        Some(json!({"location_id": loc1_id, "operator_name": "erin", "reason": "第二次转移"})),
    )
    .await;
    // 归档：loc1 move_out（位置释放）
    for to in ["stored", "processing", "transferred"] {
        let (status, _) = advance_status(&app, sample_id, to).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/status"),
        Some(json!({"to_status": "archived", "operator_name": "frank", "reason": "项目结项归档"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // loc1：样本已归档迁出，current_sample 为空；审计事件按时间倒序
    let (_, body) = call(&app, "GET", &format!("/api/v1/locations/{loc1_id}/current_sample"), None).await;
    assert!(body["sample"].is_null());
    let audits = body["recent_move_audits"].as_array().unwrap();
    assert_eq!(audits.len(), 4, "{audits:?}");
    let actions: Vec<&str> = audits.iter().map(|a| a["action"].as_str().unwrap()).collect();
    assert_eq!(actions, vec!["move_out", "move_in", "move_out", "move_in"]);
    // id 严格递减（时间倒序）
    let ids: Vec<i64> = audits.iter().map(|a| a["id"].as_i64().unwrap()).collect();
    assert!(ids.windows(2).all(|w| w[0] > w[1]), "ids not descending: {ids:?}");
    // 每条都是该位置的审计事件，且包含操作者与来源样本
    for audit in audits {
        assert_eq!(audit["entity_type"], "location");
        assert_eq!(audit["entity_id"], loc1_id);
        assert!(audit["operator_name"].is_string());
    }
    // 最近一次为归档迁出，带归档原因
    assert_eq!(audits[0]["operator_name"], "frank");
    assert_eq!(audits[0]["reason"], "项目结项归档");
    assert!(audits[0]["old_value"].as_str().unwrap().contains("MV-1"));
    // 第二次迁入来自位置变更，带变更原因
    assert_eq!(audits[1]["operator_name"], "erin");
    assert_eq!(audits[1]["reason"], "第二次转移");
    assert!(audits[1]["new_value"].as_str().unwrap().contains("MV-1"));

    // loc2：一出一进，倒序为 move_out 在前
    let (_, body) = call(&app, "GET", &format!("/api/v1/locations/{loc2_id}/current_sample"), None).await;
    assert!(body["sample"].is_null());
    let audits = body["recent_move_audits"].as_array().unwrap();
    assert_eq!(audits.len(), 2);
    assert_eq!(audits[0]["action"], "move_out");
    assert_eq!(audits[0]["operator_name"], "erin");
    assert_eq!(audits[1]["action"], "move_in");
    assert_eq!(audits[1]["operator_name"], "dave");
    assert!(audits[0]["id"].as_i64().unwrap() > audits[1]["id"].as_i64().unwrap());
}

// ---------- 重复 active 异常 ----------

#[tokio::test]
async fn duplicate_active_issue_rejected() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-905").await;
    let sample = register_sample(&app, "DUP-1", batch["id"].as_i64().unwrap(), None).await;
    let sample_id = sample["id"].as_i64().unwrap();

    // 第一次创建 -> 201
    let (status, issue) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/issues"),
        Some(json!({"issue_type": "contamination", "description": "首次", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let issue_id = issue["id"].as_i64().unwrap();

    // 同一样本同一 issue_type 再建 active 异常 -> 409
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/issues"),
        Some(json!({"issue_type": "contamination", "description": "重复", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_error_shape(&body, "DUPLICATE_ACTIVE_ISSUE");
    assert_eq!(body["details"]["sample_id"], sample_id);
    assert_eq!(body["details"]["issue_type"], "contamination");
    assert_eq!(body["details"]["existing_issue_id"], issue_id);

    // 不同 issue_type 允许并存
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/issues"),
        Some(json!({"issue_type": "temperature", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // 解除后同类型可再次创建
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{issue_id}/resolve"),
        Some(json!({"operator_name": "carol", "reason": "复检合格"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, recreated) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/issues"),
        Some(json!({"issue_type": "contamination", "description": "解除后重建", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(recreated["active"], true);
}

// ---------- 异常解除审计 ----------

#[tokio::test]
async fn resolve_issue_requires_reason_and_writes_audit() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-906").await;
    let sample = register_sample(&app, "RS-1", batch["id"].as_i64().unwrap(), None).await;
    let sample_id = sample["id"].as_i64().unwrap();
    let (status, issue) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/issues"),
        Some(json!({"issue_type": "破损", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let issue_id = issue["id"].as_i64().unwrap();

    // 缺解除说明 -> 400
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{issue_id}/resolve"),
        Some(json!({"operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "VALIDATION_ERROR");
    assert_eq!(body["details"]["field"], "reason");

    // 缺解除人 -> 400
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{issue_id}/resolve"),
        Some(json!({"operator_name": "  ", "reason": "复检合格"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_shape(&body, "VALIDATION_ERROR");
    assert_eq!(body["details"]["field"], "operator_name");

    // 两次失败后异常仍为 active
    let (_, body) = call(&app, "GET", &format!("/api/v1/batches/{}/issues", batch["id"]), None).await;
    assert_eq!(body["issues"][0]["active"], true);

    // 正常解除
    let (status, resolved) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{issue_id}/resolve"),
        Some(json!({"operator_name": "王五", "reason": "更换样本管后复检合格"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resolved["active"], false);
    assert!(resolved["resolved_at"].is_string());

    // 审计事件包含解除人与解除说明
    let (_, body) = call(&app, "GET", &format!("/api/v1/samples/{sample_id}/audits"), None).await;
    let audits = body["audits"].as_array().unwrap();
    let audit = audits
        .iter()
        .find(|a| a["action"] == "issue_resolved")
        .expect("issue_resolved audit exists");
    assert_eq!(audit["operator_name"], "王五");
    assert_eq!(audit["reason"], "更换样本管后复检合格");
    assert!(audit["old_value"].as_str().unwrap().contains("\"active\":true"));
    assert!(audit["new_value"].as_str().unwrap().contains("\"active\":false"));
}

// ---------- 批次异常明细 ----------

#[tokio::test]
async fn batch_issue_details() {
    let app = test_app().await;
    let batch = create_batch(&app, "B-907").await;
    let batch_id = batch["id"].as_i64().unwrap();
    let other_batch = create_batch(&app, "B-908").await;
    let s1 = register_sample(&app, "BD-1", batch_id, None).await;
    let s2 = register_sample(&app, "BD-2", batch_id, None).await;
    let other_sample = register_sample(&app, "BD-X", other_batch["id"].as_i64().unwrap(), None).await;

    // s1 推进到 stored，验证明细里的当前样本状态
    let (status, _) = advance_status(&app, s1["id"].as_i64().unwrap(), "stored").await;
    assert_eq!(status, StatusCode::OK);

    // s1: contamination（解除）;s2: 破损（保持 active）;其他批次的异常不应出现
    let (status, issue1) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/issues", s1["id"]),
        Some(json!({"issue_type": "contamination", "description": "疑似污染", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/issues", s2["id"]),
        Some(json!({"issue_type": "破损", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    // 其他批次的样本异常不应出现在本批次明细中
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{}/issues", other_sample["id"]),
        Some(json!({"issue_type": "破损", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{}/resolve", issue1["id"]),
        Some(json!({"operator_name": "carol", "reason": "复检合格"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, body) = call(&app, "GET", &format!("/api/v1/batches/{batch_id}/issues"), None).await;
    assert_eq!(body["count"], 2);
    let issues = body["issues"].as_array().unwrap();
    // 按时间倒序：最新（s2 破损）在前
    assert_eq!(issues[0]["sample_code"], "BD-2");
    assert_eq!(issues[0]["issue_type"], "破损");
    assert_eq!(issues[0]["active"], true);
    assert!(issues[0]["resolved_at"].is_null());
    assert_eq!(issues[0]["sample_status"], "collected");
    assert!(issues[0]["created_at"].is_string());

    assert_eq!(issues[1]["sample_code"], "BD-1");
    assert_eq!(issues[1]["issue_type"], "contamination");
    assert_eq!(issues[1]["description"], "疑似污染");
    assert_eq!(issues[1]["active"], false);
    assert!(issues[1]["resolved_at"].is_string());
    assert_eq!(issues[1]["sample_status"], "stored");

    // 批次不存在 -> 404
    let (status, body) = call(&app, "GET", "/api/v1/batches/9999/issues", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_shape(&body, "BATCH_NOT_FOUND");
}

// ---------- 一致性自检 ----------

/// 从 checks 数组中按名称取出检查结果。
fn check_by_name<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["checks"]
        .as_array()
        .expect("checks is array")
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("check {name} missing: {body}"))
}

#[tokio::test]
async fn consistency_check_passes_on_clean_data() {
    let app = test_app().await;
    let batch = create_batch(&app, "CC-1").await;
    let loc1 = create_location(&app, "L01").await;
    let loc2 = create_location(&app, "L02").await;
    let batch_id = batch["id"].as_i64().unwrap();

    // 正常全流程：登记、导入、流转、位置变更、异常新增/解除、归档
    let s1 = register_sample(&app, "CC-S1", batch_id, Some(loc1["id"].as_i64().unwrap())).await;
    let s1_id = s1["id"].as_i64().unwrap();
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [{"sample_code": "CC-S2", "sample_type": "tissue"}],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{s1_id}/location"),
        Some(json!({"location_id": loc2["id"], "operator_name": "dave", "reason": "转移"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, issue) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{s1_id}/issues"),
        Some(json!({"issue_type": "contamination", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{}/resolve", issue["id"]),
        Some(json!({"operator_name": "carol", "reason": "复检合格"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for to in ["stored", "processing", "transferred", "archived"] {
        let (status, _) = advance_status(&app, s1_id, to).await;
        assert_eq!(status, StatusCode::OK);
    }

    let (status, body) = call(&app, "GET", "/api/v1/consistency/check", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["total_issues"], 0);
    let checks = body["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 6);
    for check in checks {
        assert_eq!(check["passed"], true, "check failed: {check}");
        assert_eq!(check["issue_count"], 0);
        assert_eq!(check["issues"].as_array().unwrap().len(), 0);
        assert!(check["name"].is_string());
        assert!(check["description"].is_string());
    }
}

#[tokio::test]
async fn consistency_check_detects_drift() {
    let (app, pool) = test_app_with_pool().await;
    let batch = create_batch(&app, "CC-2").await;
    let loc1 = create_location(&app, "L01").await;
    let loc2 = create_location(&app, "L02").await;
    let loc3 = create_location(&app, "L03").await;
    let batch_id = batch["id"].as_i64().unwrap();
    let loc1_id = loc1["id"].as_i64().unwrap();

    let s1 = register_sample(&app, "DR-S1", batch_id, Some(loc1_id)).await;
    let s1_id = s1["id"].as_i64().unwrap();
    let (status, _) = advance_status(&app, s1_id, "stored").await;
    assert_eq!(status, StatusCode::OK);

    let (status, import_body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [{"sample_code": "DR-S2", "sample_type": "tissue"}],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let s2_id = import_body["samples"][0]["id"].as_i64().unwrap();

    // s1 上打一个 active 异常（之后删除其创建审计）
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{s1_id}/issues"),
        Some(json!({"issue_type": "contamination", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // s3 正常归档（之后篡改回占用位置）
    let s3 = register_sample(&app, "DR-S3", batch_id, None).await;
    let s3_id = s3["id"].as_i64().unwrap();
    for to in ["stored", "processing", "transferred", "archived"] {
        let (status, _) = advance_status(&app, s3_id, to).await;
        assert_eq!(status, StatusCode::OK);
    }

    // s4 无位置登记（之后篡改为与 s1 同位置制造冲突）
    let s4 = register_sample(&app, "DR-S4", batch_id, None).await;
    let s4_id = s4["id"].as_i64().unwrap();

    // s5 正常位置变更（之后删除其迁移审计）
    let s5 = register_sample(&app, "DR-S5", batch_id, Some(loc2["id"].as_i64().unwrap())).await;
    let s5_id = s5["id"].as_i64().unwrap();
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{s5_id}/location"),
        Some(json!({"location_id": loc3["id"], "operator_name": "dave", "reason": "转移"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // ---- 直接篡改数据库制造漂移 ----
    // 放开唯一索引以制造位置冲突
    sqlx::query("DROP INDEX uq_samples_active_location")
        .execute(&pool)
        .await
        .unwrap();
    // 1. 状态与日志不一致
    sqlx::query("UPDATE samples SET current_status = 'processing' WHERE id = ?")
        .bind(s1_id)
        .execute(&pool)
        .await
        .unwrap();
    // 2. 位置冲突：s4 与 s1 同占 loc1
    sqlx::query("UPDATE samples SET location_id = ? WHERE id = ?")
        .bind(loc1_id)
        .bind(s4_id)
        .execute(&pool)
        .await
        .unwrap();
    // 3. active 异常缺少创建审计
    sqlx::query("DELETE FROM audit_events WHERE action = 'issue_created'")
        .execute(&pool)
        .await
        .unwrap();
    // 4. 已归档样本仍占用位置
    sqlx::query("UPDATE samples SET location_id = ? WHERE id = ?")
        .bind(loc1_id)
        .bind(s3_id)
        .execute(&pool)
        .await
        .unwrap();
    // 5. 导入样本缺少 created 日志
    sqlx::query("DELETE FROM status_logs WHERE sample_id = ? AND action = 'created'")
        .bind(s2_id)
        .execute(&pool)
        .await
        .unwrap();
    // 6. 位置迁移缺少审计事件
    sqlx::query("DELETE FROM audit_events WHERE action = 'location_change' AND entity_type = 'sample'")
        .execute(&pool)
        .await
        .unwrap();

    let (status, body) = call(&app, "GET", "/api/v1/consistency/check", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], false, "{body}");
    assert!(body["total_issues"].as_i64().unwrap() >= 6);

    let c = check_by_name(&body, "status_log_consistency");
    assert_eq!(c["passed"], false);
    assert!(c["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["sample_code"] == "DR-S1" && i["current_status"] == "processing" && i["last_log_status"] == "stored"));

    let c = check_by_name(&body, "location_conflict");
    assert_eq!(c["passed"], false);
    let conflict = &c["issues"][0];
    assert_eq!(conflict["location_id"], loc1_id);
    assert_eq!(conflict["sample_count"], 2);
    let codes: Vec<&str> = conflict["sample_codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert!(codes.contains(&"DR-S1") && codes.contains(&"DR-S4"));

    let c = check_by_name(&body, "active_issue_missing_audit");
    assert_eq!(c["passed"], false);
    assert_eq!(c["issues"][0]["sample_code"], "DR-S1");
    assert_eq!(c["issues"][0]["issue_type"], "contamination");

    let c = check_by_name(&body, "archived_still_occupying");
    assert_eq!(c["passed"], false);
    assert_eq!(c["issues"][0]["sample_code"], "DR-S3");
    assert_eq!(c["issues"][0]["location_id"], loc1_id);

    let c = check_by_name(&body, "import_missing_created_log");
    assert_eq!(c["passed"], false);
    assert_eq!(c["issues"][0]["sample_code"], "DR-S2");

    let c = check_by_name(&body, "location_change_missing_audit");
    assert_eq!(c["passed"], false);
    assert_eq!(c["issues"][0]["sample_code"], "DR-S5");
    assert_eq!(c["issues"][0]["location_change_log_count"], 1);
    assert_eq!(c["issues"][0]["location_change_audit_count"], 0);
}

// ---------- README 关键接口示例 ----------

#[tokio::test]
async fn readme_key_examples() {
    let app = test_app().await;

    // 创建批次
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/batches",
        Some(json!({"batch_code": "B-001", "project_name": "肿瘤标志物研究", "owner_name": "张三", "remark": "首批"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // 创建位置（README 示例位置 + 第二个备用位置）
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/locations",
        Some(json!({"area": "冷库A", "freezer_code": "F-80-01", "shelf_code": "S-02", "slot_code": "L-07"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/locations",
        Some(json!({"area": "冷库A", "freezer_code": "F-80-02", "shelf_code": "S-01", "slot_code": "L-01"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // 批量导入
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": 1,
            "operator_name": "李四",
            "samples": [
                {"sample_code": "SMK-001", "sample_type": "血清", "location_id": 1},
                {"sample_code": "SMK-002", "sample_type": "组织", "initial_status": "stored"},
            ],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["imported"], 2);

    // 状态更新
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/samples/1/status",
        Some(json!({"to_status": "stored", "operator_name": "李四", "note": "入库", "reason": "常规入库"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 位置变更
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/samples/1/location",
        Some(json!({"location_id": 2, "operator_name": "李四", "reason": "转移至备用冰箱"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 新增 / 解除异常
    let (status, issue) = call(
        &app,
        "POST",
        "/api/v1/samples/1/issues",
        Some(json!({"issue_type": "破损", "description": "管壁裂纹", "operator_name": "王五"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{}/resolve", issue["id"]),
        Some(json!({"operator_name": "王五", "reason": "复检通过"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // README 接口一览中的查询端点全部可达
    for uri in [
        "/api/v1/batches/1/samples",
        "/api/v1/batches/1/issues",
        "/api/v1/batches/1/issue_stats",
        "/api/v1/locations/1/current_sample",
        "/api/v1/locations/1/history",
        "/api/v1/samples?status=stored",
        "/api/v1/samples/1/logs",
        "/api/v1/samples/1/audits?operator_name=李四",
        "/api/v1/consistency/check",
    ] {
        let (status, body) = call(&app, "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "GET {uri} failed: {body}");
    }
}

// ---------- snake_case 校验 ----------

fn collect_keys(value: &Value, keys: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                keys.push(k.clone());
                collect_keys(v, keys);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_keys(item, keys);
            }
        }
        _ => {}
    }
}

fn assert_all_snake_case(body: &Value, context: &str) {
    let mut keys = Vec::new();
    collect_keys(body, &mut keys);
    for key in keys {
        let valid = !key.is_empty()
            && key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            && !key.chars().next().unwrap().is_ascii_digit()
            && !key.starts_with('_');
        assert!(valid, "non-snake_case key `{key}` in {context}");
    }
}

#[tokio::test]
async fn responses_stay_snake_case() {
    let app = test_app().await;
    let batch = create_batch(&app, "SC-1").await;
    let loc = create_location(&app, "L01").await;
    let batch_id = batch["id"].as_i64().unwrap();
    let loc_id = loc["id"].as_i64().unwrap();
    let sample = register_sample(&app, "SC-S1", batch_id, Some(loc_id)).await;
    let sample_id = sample["id"].as_i64().unwrap();
    let (status, _) = advance_status(&app, sample_id, "stored").await;
    assert_eq!(status, StatusCode::OK);
    let (status, issue) = call(
        &app,
        "POST",
        &format!("/api/v1/samples/{sample_id}/issues"),
        Some(json!({"issue_type": "contamination", "operator_name": "carol"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/issues/{}/resolve", issue["id"]),
        Some(json!({"operator_name": "carol", "reason": "retest passed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 覆盖实体、查询、统计、自检与错误响应
    let mut bodies: Vec<(&str, Value)> = vec![
        ("batch", batch),
        ("location", loc),
        ("sample", sample),
        ("issue", issue),
    ];
    for (name, uri) in [
        ("batch_samples", format!("/api/v1/batches/{batch_id}/samples")),
        ("batch_issues", format!("/api/v1/batches/{batch_id}/issues")),
        ("issue_stats", format!("/api/v1/batches/{batch_id}/issue_stats")),
        ("current_sample", format!("/api/v1/locations/{loc_id}/current_sample")),
        ("location_history", format!("/api/v1/locations/{loc_id}/history")),
        ("sample_list", "/api/v1/samples?status=stored".to_string()),
        ("sample_logs", format!("/api/v1/samples/{sample_id}/logs")),
        ("sample_audits", format!("/api/v1/samples/{sample_id}/audits")),
        ("consistency", "/api/v1/consistency/check".to_string()),
    ] {
        let (status, body) = call(&app, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        bodies.push((name, body));
    }
    // 导入响应
    let (_, import_body) = call(
        &app,
        "POST",
        "/api/v1/samples/import",
        Some(json!({
            "batch_id": batch_id,
            "operator_name": "importer",
            "samples": [{"sample_code": "SC-S2", "sample_type": "tissue"}],
        })),
    )
    .await;
    bodies.push(("import", import_body));
    // 错误响应
    let (_, error_body) = call(&app, "GET", "/api/v1/samples?status=nope", None).await;
    bodies.push(("error", error_body));

    for (name, body) in bodies {
        assert_all_snake_case(&body, name);
    }
}

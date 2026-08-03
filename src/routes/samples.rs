//! 样本接口：登记、批量导入（事务）、状态更新、位置变更、查询、状态日志。

use std::collections::HashSet;

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::db;
use crate::error::{ApiJson, AppError};
use crate::issue_guard;
use crate::models::{
    ChangeLocationRequest, ImportSamplesRequest, RegisterSampleRequest, Sample, SampleListQuery,
    UpdateStatusRequest,
};
use crate::occupancy;
use crate::state_machine;
use crate::util::now_rfc3339;
use crate::validate::{optional_trimmed, require_non_empty, require_optional_non_empty};

/// POST /api/v1/samples 登记单个样本（初始状态固定为 collected）。
pub async fn register_sample(
    State(pool): State<SqlitePool>,
    ApiJson(req): ApiJson<RegisterSampleRequest>,
) -> Result<(StatusCode, Json<Sample>), AppError> {
    let sample_code = require_non_empty(&req.sample_code, "sample_code")?;
    let sample_type = require_non_empty(&req.sample_type, "sample_type")?;
    let operator = require_non_empty(&req.operator_name, "operator_name")?;
    let note = optional_trimmed(req.note.as_deref());

    let mut tx = pool.begin().await?;

    db::batches::find_batch_by_id(&mut *tx, req.batch_id)
        .await?
        .ok_or_else(|| {
            AppError::not_found("BATCH_NOT_FOUND", format!("batch {} not found", req.batch_id))
        })?;
    if db::samples::find_sample_by_code(&mut *tx, &sample_code)
        .await?
        .is_some()
    {
        return Err(AppError::conflict(
            "SAMPLE_CODE_EXISTS",
            format!("sample_code {sample_code} already exists"),
            json!({"sample_code": sample_code}),
        ));
    }
    if let Some(location_id) = req.location_id {
        occupancy::ensure_location_available(&mut tx, location_id, None).await?;
    }

    let now = now_rfc3339();
    let id = db::samples::insert_sample(
        &mut *tx,
        &sample_code,
        req.batch_id,
        &sample_type,
        state_machine::COLLECTED,
        req.location_id,
        &now,
    )
    .await?;
    db::logs::insert_log(
        &mut *tx,
        id,
        None,
        state_machine::COLLECTED,
        "created",
        &operator,
        note.as_deref(),
        None,
        req.location_id,
        &now,
    )
    .await?;
    db::audits::insert_audit(
        &mut *tx,
        "sample",
        id,
        "created",
        &operator,
        None,
        Some(
            json!({
                "sample_code": sample_code,
                "batch_id": req.batch_id,
                "sample_type": sample_type,
                "current_status": state_machine::COLLECTED,
                "location_id": req.location_id,
            })
            .to_string(),
        )
        .as_deref(),
        None,
        &now,
    )
    .await?;
    // 位置维度审计：登记即迁入
    if let Some(location_id) = req.location_id {
        db::audits::insert_audit(
            &mut *tx,
            "location",
            location_id,
            "move_in",
            &operator,
            None,
            Some(json!({"sample_id": id, "sample_code": sample_code}).to_string()).as_deref(),
            None,
            &now,
        )
        .await?;
    }
    tx.commit().await?;

    let sample = db::samples::find_sample_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::internal("sample missing after insert"))?;
    Ok((StatusCode::CREATED, Json(sample)))
}

/// POST /api/v1/samples/import 批量导入样本。
/// 整个导入在一个事务中执行：任一样本编号重复、位置非法、样本类型为空
/// 或初始状态非法时整批回滚；成功时每个样本写入 created 状态日志与审计事件。
pub async fn import_samples(
    State(pool): State<SqlitePool>,
    ApiJson(req): ApiJson<ImportSamplesRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let operator = require_non_empty(&req.operator_name, "operator_name")?;
    if req.samples.is_empty() {
        return Err(AppError::validation("samples must not be empty"));
    }

    let mut tx = pool.begin().await?;
    db::batches::find_batch_by_id(&mut *tx, req.batch_id)
        .await?
        .ok_or_else(|| {
            AppError::not_found("BATCH_NOT_FOUND", format!("batch {} not found", req.batch_id))
        })?;

    let now = now_rfc3339();
    let mut seen_codes: HashSet<String> = HashSet::new();
    let mut seen_locations: HashSet<i64> = HashSet::new();
    let mut created: Vec<Sample> = Vec::with_capacity(req.samples.len());

    for (index, item) in req.samples.iter().enumerate() {
        // 任一项校验失败直接返回错误，事务随 tx  drop 回滚，整批不落地。
        let sample_code = item.sample_code.trim();
        if sample_code.is_empty() {
            return Err(AppError::validation("sample_code must not be empty")
                .with_detail("index", json!(index))
                .with_detail("field", json!("sample_code")));
        }
        if !seen_codes.insert(sample_code.to_string()) {
            return Err(AppError::conflict(
                "SAMPLE_CODE_EXISTS",
                format!("duplicate sample_code {sample_code} in import payload"),
                json!({"index": index, "sample_code": sample_code}),
            ));
        }
        if db::samples::find_sample_by_code(&mut *tx, sample_code)
            .await?
            .is_some()
        {
            return Err(AppError::conflict(
                "SAMPLE_CODE_EXISTS",
                format!("sample_code {sample_code} already exists"),
                json!({"index": index, "sample_code": sample_code}),
            ));
        }

        let sample_type = item.sample_type.trim();
        if sample_type.is_empty() {
            return Err(AppError::validation("sample_type must not be empty")
                .with_detail("index", json!(index))
                .with_detail("sample_code", json!(sample_code))
                .with_detail("field", json!("sample_type")));
        }

        let initial_status = item
            .initial_status
            .as_deref()
            .and_then(|s| {
                let t = s.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t)
                }
            })
            .unwrap_or(state_machine::COLLECTED);
        state_machine::ensure_valid_initial_status(initial_status).map_err(|e| {
            e.with_detail("index", json!(index))
                .with_detail("sample_code", json!(sample_code))
        })?;

        if let Some(location_id) = item.location_id {
            if !seen_locations.insert(location_id) {
                return Err(AppError::conflict(
                    "LOCATION_OCCUPIED",
                    format!("location {location_id} requested twice in import payload"),
                    json!({"index": index, "location_id": location_id}),
                ));
            }
            occupancy::ensure_location_available(&mut tx, location_id, None)
                .await
                .map_err(|e| {
                    e.with_detail("index", json!(index))
                        .with_detail("sample_code", json!(sample_code))
                })?;
        }

        let id = db::samples::insert_sample(
            &mut *tx,
            sample_code,
            req.batch_id,
            sample_type,
            initial_status,
            item.location_id,
            &now,
        )
        .await?;
        db::logs::insert_log(
            &mut *tx,
            id,
            None,
            initial_status,
            "created",
            &operator,
            optional_trimmed(item.note.as_deref()).as_deref(),
            None,
            item.location_id,
            &now,
        )
        .await?;
        db::audits::insert_audit(
            &mut *tx,
            "sample",
            id,
            "created",
            &operator,
            None,
            Some(
                json!({
                    "sample_code": sample_code,
                    "batch_id": req.batch_id,
                    "sample_type": sample_type,
                    "current_status": initial_status,
                    "location_id": item.location_id,
                    "source": "import",
                })
                .to_string(),
            )
            .as_deref(),
            None,
            &now,
        )
        .await?;
        // 位置维度审计：导入即迁入
        if let Some(location_id) = item.location_id {
            db::audits::insert_audit(
                &mut *tx,
                "location",
                location_id,
                "move_in",
                &operator,
                None,
                Some(json!({"sample_id": id, "sample_code": sample_code}).to_string()).as_deref(),
                None,
                &now,
            )
            .await?;
        }

        created.push(Sample {
            id,
            sample_code: sample_code.to_string(),
            batch_id: req.batch_id,
            sample_type: sample_type.to_string(),
            current_status: initial_status.to_string(),
            location_id: item.location_id,
            last_handled_at: now.clone(),
            created_at: now.clone(),
        });
    }

    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "batch_id": req.batch_id,
            "imported": created.len(),
            "samples": created,
        })),
    ))
}

/// POST /api/v1/samples/:id/status 状态更新（状态机约束 + 归档异常阻断 + 归档释放位置）。
pub async fn update_status(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<UpdateStatusRequest>,
) -> Result<Json<Sample>, AppError> {
    let to_status = req.to_status.trim();
    state_machine::ensure_valid_status(to_status)?;
    let operator = require_non_empty(&req.operator_name, "operator_name")?;

    let mut tx = pool.begin().await?;
    let sample = db::samples::find_sample_by_id(&mut *tx, id)
        .await?
        .ok_or_else(|| AppError::not_found("SAMPLE_NOT_FOUND", format!("sample {id} not found")))?;

    // 一致性校验：current_status 必须与最后一条状态日志的 to_status 一致，
    // 否则说明样本历史已被破坏，拒绝继续流转。
    let last_log = db::logs::find_last_log_for_sample(&mut *tx, sample.id).await?;
    let consistent = matches!(&last_log, Some(log) if log.to_status == sample.current_status);
    if !consistent {
        return Err(AppError::conflict(
            "STATUS_LOG_MISMATCH",
            format!("sample {id} current_status does not match its last status log"),
            json!({
                "sample_id": id,
                "current_status": sample.current_status,
                "last_log_status": last_log.as_ref().map(|l| l.to_status.clone()),
                "last_log_id": last_log.as_ref().map(|l| l.id),
            }),
        ));
    }

    state_machine::validate_transition(&sample.current_status, to_status)?;

    // 归档前：存在 active 异常标记则阻断；同时释放位置并写位置迁出审计。
    let reason = optional_trimmed(req.reason.as_deref());
    let mut to_location_id = sample.location_id;
    if to_status == state_machine::ARCHIVED {
        issue_guard::ensure_archival_allowed(&mut tx, sample.id).await?;
        to_location_id = None;
    }

    let now = now_rfc3339();
    db::samples::update_status_and_location(&mut *tx, sample.id, to_status, to_location_id, &now)
        .await?;
    if to_status == state_machine::ARCHIVED {
        if let Some(old_location_id) = sample.location_id {
            db::audits::insert_audit(
                &mut *tx,
                "location",
                old_location_id,
                "move_out",
                &operator,
                Some(
                    json!({"sample_id": sample.id, "sample_code": sample.sample_code})
                        .to_string(),
                )
                .as_deref(),
                None,
                reason.as_deref(),
                &now,
            )
            .await?;
        }
    }
    db::logs::insert_log(
        &mut *tx,
        sample.id,
        Some(&sample.current_status),
        to_status,
        "status_update",
        &operator,
        optional_trimmed(req.note.as_deref()).as_deref(),
        sample.location_id,
        to_location_id,
        &now,
    )
    .await?;
    db::audits::insert_audit(
        &mut *tx,
        "sample",
        sample.id,
        "status_update",
        &operator,
        Some(json!({"current_status": sample.current_status}).to_string()).as_deref(),
        Some(json!({"current_status": to_status}).to_string()).as_deref(),
        reason.as_deref(),
        &now,
    )
    .await?;
    tx.commit().await?;

    let updated = db::samples::find_sample_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::internal("sample missing after update"))?;
    Ok(Json(updated))
}

/// POST /api/v1/samples/:id/location 位置变更。
/// 审计事件必须包含旧位置、新位置、操作者和变更原因（reason 必填）。
pub async fn change_location(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<ChangeLocationRequest>,
) -> Result<Json<Sample>, AppError> {
    let operator = require_non_empty(&req.operator_name, "operator_name")?;
    let reason = require_optional_non_empty(req.reason.as_deref(), "reason")?;

    let mut tx = pool.begin().await?;
    let sample = db::samples::find_sample_by_id(&mut *tx, id)
        .await?
        .ok_or_else(|| AppError::not_found("SAMPLE_NOT_FOUND", format!("sample {id} not found")))?;

    if sample.current_status == state_machine::ARCHIVED {
        return Err(AppError::conflict(
            "SAMPLE_ARCHIVED",
            format!("sample {id} is archived and holds no location"),
            json!({"sample_id": id}),
        ));
    }
    if sample.location_id == Some(req.location_id) {
        return Err(AppError::validation("new location is the same as current location")
            .with_detail("location_id", json!(req.location_id)));
    }

    occupancy::ensure_location_available(&mut tx, req.location_id, Some(sample.id)).await?;

    let now = now_rfc3339();
    db::samples::update_location(&mut *tx, sample.id, req.location_id, &now).await?;
    db::logs::insert_log(
        &mut *tx,
        sample.id,
        Some(&sample.current_status),
        &sample.current_status,
        "location_change",
        &operator,
        optional_trimmed(req.note.as_deref()).as_deref(),
        sample.location_id,
        Some(req.location_id),
        &now,
    )
    .await?;
    // 样本维度审计：旧位置 -> 新位置 + 操作者 + 变更原因
    db::audits::insert_audit(
        &mut *tx,
        "sample",
        sample.id,
        "location_change",
        &operator,
        Some(json!({"location_id": sample.location_id}).to_string()).as_deref(),
        Some(json!({"location_id": req.location_id}).to_string()).as_deref(),
        Some(&reason),
        &now,
    )
    .await?;
    // 位置维度审计：旧位置迁出、新位置迁入
    if let Some(old_location_id) = sample.location_id {
        db::audits::insert_audit(
            &mut *tx,
            "location",
            old_location_id,
            "move_out",
            &operator,
            Some(json!({"sample_id": sample.id, "sample_code": sample.sample_code}).to_string())
                .as_deref(),
            None,
            Some(&reason),
            &now,
        )
        .await?;
    }
    db::audits::insert_audit(
        &mut *tx,
        "location",
        req.location_id,
        "move_in",
        &operator,
        None,
        Some(json!({"sample_id": sample.id, "sample_code": sample.sample_code}).to_string())
            .as_deref(),
        Some(&reason),
        &now,
    )
    .await?;
    tx.commit().await?;

    let updated = db::samples::find_sample_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::internal("sample missing after location change"))?;
    Ok(Json(updated))
}

/// GET /api/v1/samples?status=... 按状态筛选样本（不传 status 返回全部）。
pub async fn list_samples(
    State(pool): State<SqlitePool>,
    Query(query): Query<SampleListQuery>,
) -> Result<Json<Value>, AppError> {
    let status = optional_trimmed(query.status.as_deref());
    if let Some(status) = status.as_deref() {
        state_machine::ensure_valid_status(status)?;
    }
    let samples = db::samples::list_samples_by_status(&pool, status.as_deref()).await?;
    let count = samples.len();
    Ok(Json(json!({
        "samples": samples,
        "count": count,
    })))
}

/// GET /api/v1/samples/:id/logs 查看样本完整状态日志。
pub async fn sample_logs(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, AppError> {
    db::samples::find_sample_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::not_found("SAMPLE_NOT_FOUND", format!("sample {id} not found")))?;
    let logs = db::logs::list_logs_for_sample(&pool, id).await?;
    Ok(Json(json!({
        "sample_id": id,
        "logs": logs,
    })))
}

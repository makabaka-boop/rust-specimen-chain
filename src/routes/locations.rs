//! 存放位置接口：创建位置、查询位置当前样本、位置最近迁入迁出记录。

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::db;
use crate::error::{ApiJson, AppError};
use crate::models::{CreateLocationRequest, Location};
use crate::util::now_rfc3339;
use crate::validate::{optional_trimmed, require_non_empty};

/// POST /api/v1/locations 创建位置（area/freezer_code/shelf_code/slot_code 四元组唯一）。
pub async fn create_location(
    State(pool): State<SqlitePool>,
    ApiJson(req): ApiJson<CreateLocationRequest>,
) -> Result<(StatusCode, Json<Location>), AppError> {
    let area = require_non_empty(&req.area, "area")?;
    let freezer_code = require_non_empty(&req.freezer_code, "freezer_code")?;
    let shelf_code = require_non_empty(&req.shelf_code, "shelf_code")?;
    let slot_code = require_non_empty(&req.slot_code, "slot_code")?;

    if db::locations::find_location_by_key(&pool, &area, &freezer_code, &shelf_code, &slot_code)
        .await?
        .is_some()
    {
        return Err(AppError::conflict(
            "LOCATION_EXISTS",
            "location with same area/freezer_code/shelf_code/slot_code already exists",
            json!({
                "area": area,
                "freezer_code": freezer_code,
                "shelf_code": shelf_code,
                "slot_code": slot_code,
            }),
        ));
    }

    let now = now_rfc3339();
    let operator =
        optional_trimmed(req.operator_name.as_deref()).unwrap_or_else(|| "system".to_string());

    let mut tx = pool.begin().await?;
    let id = db::locations::insert_location(&mut *tx, &area, &freezer_code, &shelf_code, &slot_code)
        .await?;
    db::audits::insert_audit(
        &mut *tx,
        "location",
        id,
        "create",
        &operator,
        None,
        Some(
            json!({
                "area": area,
                "freezer_code": freezer_code,
                "shelf_code": shelf_code,
                "slot_code": slot_code,
            })
            .to_string(),
        )
        .as_deref(),
        None,
        &now,
    )
    .await?;
    tx.commit().await?;

    let location = db::locations::find_location_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::internal("location missing after insert"))?;
    Ok((StatusCode::CREATED, Json(location)))
}

/// GET /api/v1/locations/:id/current_sample
/// 返回位置当前存放的未归档样本，以及该位置最近 10 条迁入/迁出审计事件。
pub async fn current_sample_at_location(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, AppError> {
    let location = db::locations::find_location_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::not_found("LOCATION_NOT_FOUND", format!("location {id} not found")))?;
    let sample = db::samples::find_current_sample_at_location(&pool, id).await?;
    let recent_move_audits = db::audits::list_move_audits_for_location(&pool, id).await?;
    Ok(Json(json!({
        "location": location,
        "sample": sample,
        "recent_move_audits": recent_move_audits,
    })))
}

/// GET /api/v1/locations/:id/history 位置最近 10 条迁入/迁出记录。
pub async fn location_history(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, AppError> {
    db::locations::find_location_by_id(&pool, id)
        .await?
        .ok_or_else(|| AppError::not_found("LOCATION_NOT_FOUND", format!("location {id} not found")))?;
    let records = db::logs::list_location_history(&pool, id).await?;
    Ok(Json(json!({
        "location_id": id,
        "records": records,
    })))
}

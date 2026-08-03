use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sqlx::SqlitePool;

use crate::error::AppResult;
use crate::models::*;
use crate::repository;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
}

pub fn build_router(pool: SqlitePool) -> Router {
    let state = AppState { pool };

    Router::new()
        .route("/api/v1/batches", post(create_batch))
        .route("/api/v1/batches/:batch_id", get(get_batch))
        .route(
            "/api/v1/batches/:batch_id/anomaly-stats",
            get(batch_anomaly_stats),
        )
        .route(
            "/api/v1/batches/:batch_id/anomalies",
            get(list_batch_anomalies),
        )
        .route("/api/v1/locations", post(create_location))
        .route("/api/v1/locations/:location_id", get(get_location))
        .route(
            "/api/v1/locations/:location_id/current-sample",
            get(get_location_detail),
        )
        .route(
            "/api/v1/locations/:location_id/movements",
            get(list_location_movements),
        )
        .route("/api/v1/samples", post(register_sample))
        .route("/api/v1/samples/import", post(import_samples))
        .route("/api/v1/samples/by-batch/:batch_id", get(list_samples_by_batch))
        .route("/api/v1/samples/by-status/:status", get(list_samples_by_status))
        .route("/api/v1/samples/:sample_id", get(get_sample))
        .route("/api/v1/samples/:sample_id/status", put(update_sample_status))
        .route(
            "/api/v1/samples/:sample_id/location",
            put(change_sample_location),
        )
        .route(
            "/api/v1/samples/:sample_id/status-logs",
            get(list_sample_status_logs),
        )
        .route(
            "/api/v1/samples/:sample_id/anomalies",
            post(create_anomaly),
        )
        .route(
            "/api/v1/anomalies/:anomaly_id/resolve",
            post(resolve_anomaly),
        )
        .route("/api/v1/audit-events", get(list_audit_events))
        .route("/api/v1/consistency-checks", get(run_consistency_checks))
        .with_state(state)
}

async fn create_batch(
    State(state): State<AppState>,
    Json(req): Json<CreateBatchRequest>,
) -> AppResult<(StatusCode, Json<Batch>)> {
    let batch = repository::create_batch(&state.pool, &req).await?;
    Ok((StatusCode::CREATED, Json(batch)))
}

async fn get_batch(
    State(state): State<AppState>,
    Path(batch_id): Path<i64>,
) -> AppResult<Json<Batch>> {
    let batch = repository::get_batch_by_id(&state.pool, batch_id).await?;
    Ok(Json(batch))
}

async fn batch_anomaly_stats(
    State(state): State<AppState>,
    Path(batch_id): Path<i64>,
) -> AppResult<Json<BatchAnomalyStats>> {
    let stats = repository::batch_anomaly_stats(&state.pool, batch_id).await?;
    Ok(Json(stats))
}

async fn list_batch_anomalies(
    State(state): State<AppState>,
    Path(batch_id): Path<i64>,
) -> AppResult<Json<Vec<BatchAnomalyDetail>>> {
    let details = repository::list_batch_anomalies(&state.pool, batch_id).await?;
    Ok(Json(details))
}

async fn create_location(
    State(state): State<AppState>,
    Json(req): Json<CreateLocationRequest>,
) -> AppResult<(StatusCode, Json<Location>)> {
    let location = repository::create_location(&state.pool, &req).await?;
    Ok((StatusCode::CREATED, Json(location)))
}

async fn get_location(
    State(state): State<AppState>,
    Path(location_id): Path<i64>,
) -> AppResult<Json<Location>> {
    let location = repository::get_location_by_id(&state.pool, location_id).await?;
    Ok(Json(location))
}

async fn get_location_detail(
    State(state): State<AppState>,
    Path(location_id): Path<i64>,
) -> AppResult<Json<LocationDetailResponse>> {
    let detail = repository::get_location_detail(&state.pool, location_id).await?;
    Ok(Json(detail))
}

async fn list_location_movements(
    State(state): State<AppState>,
    Path(location_id): Path<i64>,
) -> AppResult<Json<Vec<LocationMovementRecord>>> {
    let records = repository::list_location_movements(&state.pool, location_id).await?;
    Ok(Json(records))
}

async fn register_sample(
    State(state): State<AppState>,
    Json(req): Json<RegisterSampleRequest>,
) -> AppResult<(StatusCode, Json<Sample>)> {
    let sample = repository::register_sample(&state.pool, &req).await?;
    Ok((StatusCode::CREATED, Json(sample)))
}

async fn import_samples(
    State(state): State<AppState>,
    Json(req): Json<ImportSamplesRequest>,
) -> AppResult<(StatusCode, Json<ImportSamplesResponse>)> {
    let result = repository::import_samples(&state.pool, &req).await?;
    Ok((StatusCode::CREATED, Json(result)))
}

async fn list_samples_by_batch(
    State(state): State<AppState>,
    Path(batch_id): Path<i64>,
) -> AppResult<Json<Vec<Sample>>> {
    let samples = repository::list_samples_by_batch(&state.pool, batch_id).await?;
    Ok(Json(samples))
}

async fn list_samples_by_status(
    State(state): State<AppState>,
    Path(status): Path<String>,
) -> AppResult<Json<Vec<Sample>>> {
    let samples = repository::list_samples_by_status(&state.pool, &status).await?;
    Ok(Json(samples))
}

async fn get_sample(
    State(state): State<AppState>,
    Path(sample_id): Path<i64>,
) -> AppResult<Json<Sample>> {
    let sample = repository::get_sample_by_id(&state.pool, sample_id).await?;
    Ok(Json(sample))
}

async fn update_sample_status(
    State(state): State<AppState>,
    Path(sample_id): Path<i64>,
    Json(req): Json<UpdateStatusRequest>,
) -> AppResult<Json<Sample>> {
    let sample = repository::update_sample_status(&state.pool, sample_id, &req).await?;
    Ok(Json(sample))
}

async fn change_sample_location(
    State(state): State<AppState>,
    Path(sample_id): Path<i64>,
    Json(req): Json<ChangeLocationRequest>,
) -> AppResult<Json<Sample>> {
    let sample = repository::change_sample_location(&state.pool, sample_id, &req).await?;
    Ok(Json(sample))
}

async fn list_sample_status_logs(
    State(state): State<AppState>,
    Path(sample_id): Path<i64>,
) -> AppResult<Json<Vec<StatusLog>>> {
    let logs = repository::list_status_logs(&state.pool, sample_id).await?;
    Ok(Json(logs))
}

async fn create_anomaly(
    State(state): State<AppState>,
    Path(sample_id): Path<i64>,
    Json(req): Json<CreateAnomalyRequest>,
) -> AppResult<(StatusCode, Json<AnomalyMark>)> {
    let anomaly = repository::create_anomaly(&state.pool, sample_id, &req).await?;
    Ok((StatusCode::CREATED, Json(anomaly)))
}

async fn resolve_anomaly(
    State(state): State<AppState>,
    Path(anomaly_id): Path<i64>,
    Json(req): Json<ResolveAnomalyRequest>,
) -> AppResult<Json<AnomalyMark>> {
    let anomaly = repository::resolve_anomaly(&state.pool, anomaly_id, &req).await?;
    Ok(Json(anomaly))
}

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    pub sample_id: Option<i64>,
    pub operator_name: Option<String>,
}

async fn list_audit_events(
    State(state): State<AppState>,
    Query(query): Query<AuditQuery>,
) -> AppResult<Json<Vec<AuditEvent>>> {
    let events = repository::list_audit_events(
        &state.pool,
        query.sample_id,
        query.operator_name.as_deref(),
    )
    .await?;
    Ok(Json(events))
}

async fn run_consistency_checks(
    State(state): State<AppState>,
) -> AppResult<Json<ConsistencyReport>> {
    let report = repository::run_consistency_checks(&state.pool).await?;
    Ok(Json(report))
}

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;

use crate::db::models::*;
use crate::error::AppResult;
use crate::services::Services;

pub fn app_router(services: Services) -> Router {
    Router::new()
        .route("/api/v1/batches", post(create_batch).get(list_batches))
        .route("/api/v1/batches/:id/stats", get(batch_anomaly_stats))
        .route("/api/v1/batches/:id/anomalies", get(list_batch_anomalies))
        .route("/api/v1/locations", post(create_location))
        .route("/api/v1/locations/:id/current-sample", get(get_current_sample_at_location))
        .route(
            "/api/v1/locations/:id/move-records",
            get(get_location_move_records),
        )
        .route("/api/v1/samples", post(register_sample))
        .route("/api/v1/samples/bulk-import", post(bulk_import_samples))
        .route("/api/v1/samples/:id", get(get_sample))
        .route("/api/v1/samples/:id/status", put(update_sample_status))
        .route("/api/v1/samples/:id/location", put(change_sample_location))
        .route("/api/v1/samples/:id/logs", get(get_sample_status_logs))
        .route("/api/v1/samples/by-batch/:batch_id", get(list_samples_by_batch))
        .route("/api/v1/samples/by-status/:status", get(list_samples_by_status))
        .route("/api/v1/anomalies", post(create_anomaly))
        .route("/api/v1/anomalies/:id/resolve", post(resolve_anomaly))
        .route("/api/v1/audit-events", get(query_audit_events))
        .route("/api/v1/consistency/check", get(run_consistency_check))
        .with_state(services)
}

async fn create_batch(
    State(svc): State<Services>,
    Json(req): Json<CreateBatchRequest>,
) -> AppResult<(StatusCode, Json<Batch>)> {
    let batch = svc.create_batch(&req).await?;
    Ok((StatusCode::CREATED, Json(batch)))
}

async fn list_batches(State(svc): State<Services>) -> AppResult<Json<Vec<Batch>>> {
    let batches = svc.list_batches().await?;
    Ok(Json(batches))
}

async fn batch_anomaly_stats(
    State(svc): State<Services>,
    Path(id): Path<i64>,
) -> AppResult<Json<BatchAnomalyStats>> {
    let stats = svc.get_batch_anomaly_stats(id).await?;
    Ok(Json(stats))
}

async fn list_batch_anomalies(
    State(svc): State<Services>,
    Path(id): Path<i64>,
) -> AppResult<Json<Vec<BatchAnomalyDetail>>> {
    let details = svc.list_anomalies_by_batch(id).await?;
    Ok(Json(details))
}

async fn create_location(
    State(svc): State<Services>,
    Json(req): Json<CreateLocationRequest>,
) -> AppResult<(StatusCode, Json<Location>)> {
    let loc = svc.create_location(&req).await?;
    Ok((StatusCode::CREATED, Json(loc)))
}

async fn get_current_sample_at_location(
    State(svc): State<Services>,
    Path(id): Path<i64>,
) -> AppResult<Json<LocationDetailResponse>> {
    let detail = svc.get_location_detail(id).await?;
    Ok(Json(detail))
}

async fn get_location_move_records(
    State(svc): State<Services>,
    Path(id): Path<i64>,
) -> AppResult<Json<Vec<LocationMoveRecord>>> {
    let records = svc.get_location_move_records(id).await?;
    Ok(Json(records))
}

async fn register_sample(
    State(svc): State<Services>,
    Json(req): Json<RegisterSampleRequest>,
) -> AppResult<(StatusCode, Json<Sample>)> {
    let sample = svc.register_sample(&req).await?;
    Ok((StatusCode::CREATED, Json(sample)))
}

async fn bulk_import_samples(
    State(svc): State<Services>,
    Json(req): Json<BulkImportRequest>,
) -> AppResult<(StatusCode, Json<BulkImportResponse>)> {
    let resp = svc.bulk_import_samples(&req).await?;
    Ok((StatusCode::CREATED, Json(resp)))
}

async fn get_sample(
    State(svc): State<Services>,
    Path(id): Path<i64>,
) -> AppResult<Json<SampleWithRelations>> {
    let sample = svc.get_sample(id).await?;
    Ok(Json(sample))
}

async fn update_sample_status(
    State(svc): State<Services>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateStatusRequest>,
) -> AppResult<Json<Sample>> {
    let sample = svc.update_sample_status(id, &req).await?;
    Ok(Json(sample))
}

async fn change_sample_location(
    State(svc): State<Services>,
    Path(id): Path<i64>,
    Json(req): Json<ChangeLocationRequest>,
) -> AppResult<Json<Sample>> {
    let sample = svc.change_sample_location(id, &req).await?;
    Ok(Json(sample))
}

async fn get_sample_status_logs(
    State(svc): State<Services>,
    Path(id): Path<i64>,
) -> AppResult<Json<Vec<StatusLog>>> {
    let logs = svc.get_sample_status_log(id).await?;
    Ok(Json(logs))
}

async fn list_samples_by_batch(
    State(svc): State<Services>,
    Path(batch_id): Path<i64>,
) -> AppResult<Json<Vec<SampleWithRelations>>> {
    let samples = svc.list_samples_by_batch(batch_id).await?;
    Ok(Json(samples))
}

async fn list_samples_by_status(
    State(svc): State<Services>,
    Path(status): Path<String>,
) -> AppResult<Json<Vec<SampleWithRelations>>> {
    let samples = svc.list_samples_by_status(&status).await?;
    Ok(Json(samples))
}

async fn create_anomaly(
    State(svc): State<Services>,
    Json(req): Json<CreateAnomalyRequest>,
) -> AppResult<(StatusCode, Json<Anomaly>)> {
    let anomaly = svc.create_anomaly(&req).await?;
    Ok((StatusCode::CREATED, Json(anomaly)))
}

async fn resolve_anomaly(
    State(svc): State<Services>,
    Path(id): Path<i64>,
    Json(req): Json<ResolveAnomalyRequest>,
) -> AppResult<Json<Anomaly>> {
    let anomaly = svc.resolve_anomaly(id, &req).await?;
    Ok(Json(anomaly))
}

#[derive(Debug, Deserialize)]
struct AuditQuery {
    sample_id: Option<i64>,
    operator_name: Option<String>,
}

async fn query_audit_events(
    State(svc): State<Services>,
    Query(q): Query<AuditQuery>,
) -> AppResult<Json<Vec<AuditEvent>>> {
    let events = svc
        .query_audit_events(q.sample_id, q.operator_name.as_deref())
        .await?;
    Ok(Json(events))
}

async fn run_consistency_check(
    State(svc): State<Services>,
) -> AppResult<Json<ConsistencyReport>> {
    let report = svc.run_consistency_checks().await?;
    Ok(Json(report))
}

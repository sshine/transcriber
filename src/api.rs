use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::path::Path;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, Request, State};
use axum::http::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Utc;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::model::{CreatedJob, ErrorBody, Job, JobEvent, JobOptions, JobStatus, JobView, Stage};
use crate::state::{AppState, SharedState};

pub fn router(state: SharedState) -> Router {
    let v1 = Router::new()
        .route("/jobs", post(create_job).get(list_jobs))
        .route("/jobs/{id}", get(get_job).delete(delete_job))
        .route("/jobs/{id}/events", get(events))
        .route("/jobs/{id}/result", get(result_zip))
        .route("/jobs/{id}/result/{artifact}", get(result_artifact))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth));

    Router::new()
        .route("/healthz", get(health))
        .nest("/v1", v1)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn auth(
    State(state): State<SharedState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if let Some(token) = &state.config.token {
        let expected = format!("Bearer {token}");
        let supplied = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if supplied != expected {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "a valid bearer token is required",
            ));
        }
    }
    Ok(next.run(request).await)
}

#[derive(Debug, Default, Deserialize)]
struct CreateQuery {
    filename: Option<String>,
    mode: Option<String>,
    language: Option<String>,
    model: Option<String>,
    num_speakers: Option<u32>,
    agent_speaker: Option<String>,
    formats: Option<String>,
}

async fn create_job(
    State(state): State<SharedState>,
    Query(query): Query<CreateQuery>,
    request: Request,
) -> Result<(StatusCode, Json<CreatedJob>), ApiError> {
    let max = state.config.max_upload_bytes;
    if let Some(length) = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
    {
        if length > max {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                format!("upload is larger than the {max} byte limit"),
            ));
        }
    }

    let mut options = JobOptions {
        mode: match query.mode.as_deref() {
            Some(value) => value
                .parse()
                .map_err(|error: String| ApiError::bad_request(error))?,
            None => state.config.default_mode,
        },
        language: query.language.unwrap_or_else(|| "auto".to_owned()),
        model: query.model,
        num_speakers: query.num_speakers.unwrap_or(2),
        agent_speaker: query.agent_speaker,
        formats: match query.formats {
            Some(value) => value
                .split(',')
                .map(|part| part.trim().to_owned())
                .filter(|part| !part.is_empty())
                .collect(),
            None => JobOptions::default().formats,
        },
    };
    options.normalize().map_err(ApiError::bad_request)?;
    if let Some(model) = &options.model {
        let configured = &state.config.model_label;
        if model != configured && model != "default" && model != &model_stem(&state.config.model) {
            return Err(ApiError::bad_request(format!(
                "only the configured model is available: {configured}"
            )));
        }
    }
    if options.mode.is_full() && state.diarization.is_none() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "diarization_unavailable",
            "full mode requires diarization models; start the service with \
             --segmentation-model and --embedding-model, or use mode=transcribe",
        ));
    }

    let input_name = query
        .filename
        .as_deref()
        .map(sanitize_filename)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "upload".to_owned());
    let extension = input_name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| !extension.is_empty() && extension.len() <= 8)
        .unwrap_or("bin");

    let id = Uuid::now_v7().to_string();
    let job_dir = state.job_dir(&id);
    tokio::fs::create_dir_all(&job_dir).await?;
    let input_path = job_dir.join(format!("input.{extension}"));
    let result_dir = state.result_dir(&id);

    let mut body = request.into_body().into_data_stream();
    let mut file = tokio::fs::File::create(&input_path).await?;
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|error| {
            ApiError::new(StatusCode::BAD_REQUEST, "upload_failed", error.to_string())
        })?;
        total += chunk.len();
        if total > max {
            drop(file);
            let _ = tokio::fs::remove_file(&input_path).await;
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                format!("upload is larger than the {max} byte limit"),
            ));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);

    if total == 0 {
        let _ = tokio::fs::remove_file(&input_path).await;
        return Err(ApiError::bad_request("the uploaded audio is empty"));
    }

    let job = Job {
        id: id.clone(),
        status: JobStatus::Queued,
        options,
        input_name,
        input_path: input_path.to_string_lossy().into_owned(),
        input_sha256: Some(hex_sha256(hasher.finalize().as_ref())),
        duration_seconds: None,
        created_at: Utc::now(),
        started_at: None,
        finished_at: None,
        stage: Stage::Queued,
        progress: 0.0,
        error: None,
        result_dir: result_dir.to_string_lossy().into_owned(),
    };
    state.store.create(&job).await?;
    state.notify.notify_one();

    let queue_position = state.store.queue_position(&job).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(CreatedJob {
            id: job.id.clone(),
            status: job.status,
            queue_position,
            status_url: format!("/v1/jobs/{}", job.id),
            events_url: format!("/v1/jobs/{}/events", job.id),
            result_url: format!("/v1/jobs/{}/result", job.id),
        }),
    ))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    limit: Option<u32>,
}

async fn list_jobs(
    State(state): State<SharedState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Vec<JobView>>, ApiError> {
    let jobs = state.store.list(query.limit.unwrap_or(20).min(200)).await?;
    let mut views = Vec::with_capacity(jobs.len());
    for job in jobs {
        views.push(build_view(&state, &job).await?);
    }
    Ok(Json(views))
}

async fn get_job(
    State(state): State<SharedState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<JobView>, ApiError> {
    let job = state
        .store
        .get(&id)
        .await?
        .ok_or_else(|| ApiError::not_found("no such job"))?;
    Ok(Json(build_view(&state, &job).await?))
}

async fn delete_job(
    State(state): State<SharedState>,
    AxumPath(id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    let job = state
        .store
        .get(&id)
        .await?
        .ok_or_else(|| ApiError::not_found("no such job"))?;
    if !job.status.is_terminal() {
        state.store.cancel(&id).await?;
        if let Some(token) = state.cancellations.lock().await.get(&id) {
            token.cancel();
        }
        return Ok(StatusCode::ACCEPTED);
    }
    let _ = tokio::fs::remove_dir_all(state.job_dir(&id)).await;
    state.store.delete(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn events(
    State(state): State<SharedState>,
    AxumPath(id): AxumPath<String>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| event_loop(socket, state, id))
}

async fn event_loop(mut socket: WebSocket, state: SharedState, id: String) {
    let mut seq = 0u64;
    loop {
        let Ok(Some(job)) = state.store.get(&id).await else {
            let _ = socket.send(Message::Close(None)).await;
            return;
        };
        let Ok(view) = build_view(&state, &job).await else {
            let _ = socket.send(Message::Close(None)).await;
            return;
        };
        let terminal = view.status.is_terminal();
        let event = JobEvent {
            seq,
            event: if terminal {
                view.status.to_string()
            } else if view.status == JobStatus::Running {
                "progress".to_owned()
            } else {
                "snapshot".to_owned()
            },
            job: view,
        };
        seq += 1;
        let Ok(payload) = serde_json::to_string(&event) else {
            return;
        };
        if socket.send(Message::Text(payload.into())).await.is_err() {
            return;
        }
        if terminal {
            let _ = socket.send(Message::Close(None)).await;
            return;
        }

        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) if text.contains("cancel") => {
                        let _ = state.store.cancel(&id).await;
                        if let Some(token) = state.cancellations.lock().await.get(&id) {
                            token.cancel();
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => return,
                    Some(Err(_)) => return,
                    _ => {}
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(750)) => {}
        }
    }
}

async fn result_zip(
    State(state): State<SharedState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, ApiError> {
    let job = completed_job(&state, &id).await?;
    let dir = Path::new(&job.result_dir).to_path_buf();
    let bytes = tokio::task::spawn_blocking(move || zip_dir(&dir))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))??;
    Ok(binary_response("application/zip", bytes))
}

async fn result_artifact(
    State(state): State<SharedState>,
    AxumPath((id, artifact)): AxumPath<(String, String)>,
) -> Result<Response, ApiError> {
    let job = completed_job(&state, &id).await?;
    let name = artifact_name(&artifact).ok_or_else(|| ApiError::not_found("unknown artifact"))?;
    let path = Path::new(&job.result_dir).join(name);
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError::not_found("artifact has not been produced"))?;
    Ok(binary_response(content_type(name), bytes))
}

async fn completed_job(state: &AppState, id: &str) -> Result<Job, ApiError> {
    let job = state
        .store
        .get(id)
        .await?
        .ok_or_else(|| ApiError::not_found("no such job"))?;
    if job.status != JobStatus::Completed {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "not_completed",
            format!("job is {}", job.status),
        ));
    }
    Ok(job)
}

#[derive(Debug, Serialize)]
struct Health {
    status: &'static str,
    version: &'static str,
    model: String,
    diarization: bool,
    uptime_seconds: i64,
}

async fn health(State(state): State<SharedState>) -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        model: configured_model_name(&state.config),
        diarization: state.diarization.is_some(),
        uptime_seconds: (Utc::now() - state.started_at).num_seconds(),
    })
}

async fn build_view(state: &AppState, job: &Job) -> Result<JobView, ApiError> {
    let live = state.live.lock().await.get(&job.id).cloned();
    let queue_position = if job.status == JobStatus::Queued {
        Some(state.store.queue_position(job).await?)
    } else {
        None
    };
    Ok(JobView {
        id: job.id.clone(),
        status: job.status,
        options: job.options.clone(),
        input_name: job.input_name.clone(),
        created_at: job.created_at,
        started_at: job.started_at,
        finished_at: job.finished_at,
        stage: live.as_ref().map_or(job.stage, |live| live.stage),
        progress: live.as_ref().map_or(job.progress, |live| live.progress),
        stage_progress: live.as_ref().and_then(|live| live.stage_progress),
        audio_seconds: live.as_ref().and_then(|live| live.audio_seconds),
        audio_total_seconds: live.as_ref().and_then(|live| live.audio_total_seconds),
        queue_position,
        error: job.error.clone(),
        status_url: format!("/v1/jobs/{}", job.id),
        events_url: format!("/v1/jobs/{}/events", job.id),
        result_url: format!("/v1/jobs/{}/result", job.id),
    })
}

fn configured_model_name(config: &crate::config::ServerConfig) -> String {
    config.model_label.clone()
}

fn model_stem(path: &Path) -> String {
    path.file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn sanitize_filename(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "upload".to_owned());
    base.chars()
        .map(|character| {
            if character.is_control() || matches!(character, '/' | '\\') {
                '_'
            } else {
                character
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn artifact_name(artifact: &str) -> Option<&'static str> {
    Some(match artifact {
        "json" | "transcript.json" => "transcript.json",
        "txt" | "transcript.txt" => "transcript.txt",
        "srt" | "transcript.srt" => "transcript.srt",
        "md" | "transcript.md" => "transcript.md",
        "vtt" | "transcript.vtt" => "transcript.vtt",
        "tsv" | "transcript.tsv" => "transcript.tsv",
        "raw.txt" | "transcript.raw.txt" => "transcript.raw.txt",
        "raw.srt" | "transcript.raw.srt" => "transcript.raw.srt",
        "vad.csv" => "vad.csv",
        "diarization.txt" => "diarization.txt",
        "overlaps.csv" => "overlaps.csv",
        "overlaps-annotated.csv" => "overlaps-annotated.csv",
        "turns.jsonl" => "turns.jsonl",
        "manifest.json" => "manifest.json",
        _ => return None,
    })
}

fn content_type(name: &str) -> &'static str {
    if name.ends_with(".json") || name.ends_with(".jsonl") {
        "application/json"
    } else if name.ends_with(".md") {
        "text/markdown; charset=utf-8"
    } else if name.ends_with(".csv") {
        "text/csv; charset=utf-8"
    } else if name.ends_with(".srt") {
        "application/x-subrip; charset=utf-8"
    } else if name.ends_with(".vtt") {
        "text/vtt; charset=utf-8"
    } else {
        "text/plain; charset=utf-8"
    }
}

fn binary_response(content_type: &'static str, bytes: Vec<u8>) -> Response {
    let mut response = Response::new(Body::from(bytes));
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

fn zip_dir(dir: &Path) -> Result<Vec<u8>, ApiError> {
    let mut buffer = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for entry in
            std::fs::read_dir(dir).map_err(|error| ApiError::internal(error.to_string()))?
        {
            let entry = entry.map_err(|error| ApiError::internal(error.to_string()))?;
            if !entry.path().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let bytes = std::fs::read(entry.path())
                .map_err(|error| ApiError::internal(error.to_string()))?;
            entries.insert(name, bytes);
        }
        for (name, bytes) in entries {
            writer
                .start_file(name, options)
                .map_err(|error| ApiError::internal(error.to_string()))?;
            writer
                .write_all(&bytes)
                .map_err(|error| ApiError::internal(error.to_string()))?;
        }
        writer
            .finish()
            .map_err(|error| ApiError::internal(error.to_string()))?;
    }
    Ok(buffer.into_inner())
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    body: ErrorBody,
}

impl ApiError {
    fn new(status: StatusCode, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status,
            body: ErrorBody::new(code, message),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        tracing::error!(%error, "request failed");
        Self::internal(format!("{error:#}"))
    }
}

impl From<std::io::Error> for ApiError {
    fn from(error: std::io::Error) -> Self {
        Self::internal(error.to_string())
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        Self::internal(error.to_string())
    }
}

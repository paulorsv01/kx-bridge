//! The v2 API. Each handler names its operation in `api/openapi.yaml`.

use std::convert::Infallible;
use std::fmt::Display;
use std::str::FromStr;
use std::time::Duration;

use axum::body::Body as HttpBody;
use axum::extract::multipart::Multipart;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use futures::StreamExt;
use kx_types::*;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_stream::wrappers::BroadcastStream;
use tokio_util::io::ReaderStream;

use crate::AppState;
use crate::auth::{Access, require};
use crate::error::ApiError;
use crate::extract::{Body, Form, Path1, Query};
use crate::sse;

type Reply<T> = Result<Json<T>, ApiError>;
/// `202`: published; the printer's report changes the state.
type Accepted<T> = Result<(StatusCode, Json<T>), ApiError>;
type App = State<AppState>;

/// OrcaSlicer refuses to upload more than this too.
pub(crate) const UPLOAD_LIMIT: u64 = 1 << 30;
const PROFILES_LIMIT: u64 = 32 << 20;
/// A painted scene names many triangles.
const JOB_LIMIT: usize = 64 << 20;

/// Operations of both listeners (`x-surface: [ui, mcp]`).
pub(crate) fn shared(state: &AppState) -> Router<AppState> {
    let api = Router::new()
        .route("/api/v2/system/update", get(get_update_status))
        .route("/api/v2/preferences", get(get_preferences))
        .route("/api/v2/printer", get(get_printer_state))
        .route("/api/v2/printer/light", post(set_light))
        .route("/api/v2/printer/speed-mode", post(set_speed_mode))
        .route("/api/v2/printer/storage", get(list_printer_storage))
        .route("/api/v2/camera", get(get_camera_status))
        .route("/api/v2/filament/slots", get(list_filament_slots))
        .route("/api/v2/filament/profiles", get(list_filament_profiles))
        .route("/api/v2/files", get(list_files).post(upload_file).layer(DefaultBodyLimit::disable()))
        .route("/api/v2/files/{file_id}", get(get_file))
        .route("/api/v2/presets", get(list_presets))
        .route("/api/v2/presets/settings", get(get_settings))
        .route("/api/v2/jobs", get(list_jobs).post(create_job).layer(DefaultBodyLimit::max(JOB_LIMIT)))
        .route("/api/v2/jobs/{job_id}", get(get_job))
        .route("/api/v2/jobs/{job_id}/send", post(send_job))
        .route("/api/v2/jobs/{job_id}/print", post(print_job))
        .route("/api/v2/jobs/{job_id}/pause", post(pause_job))
        .route("/api/v2/jobs/{job_id}/resume", post(resume_job))
        .route("/api/v2/jobs/{job_id}/cancel", post(cancel_job))
        .route("/api/v2/jobs/{job_id}/discard", post(discard_job))
        .route("/api/v2/events", get(list_events));
    let images = Router::new()
        .route("/api/v2/camera/snapshot", get(get_camera_snapshot))
        .route("/api/v2/files/{file_id}/thumbnail", get(get_file_thumbnail))
        .route("/api/v2/jobs/{job_id}/preview", get(get_job_preview));
    Router::new().route("/api/v2/health", get(get_health)).merge(protect(api, state, Access::Api)).merge(protect(
        images,
        state,
        Access::ApiOrStreamToken(StreamTokenScope::Camera),
    ))
}

/// Operations of the UI listener alone (`x-surface: [ui]`).
pub(crate) fn ui_only(state: &AppState) -> Router<AppState> {
    let api = Router::new()
        .route("/api/v2/system", get(get_system))
        .route("/api/v2/system/update/check", post(check_for_update))
        .route("/api/v2/preferences", patch(update_preferences))
        .route("/api/v2/printer/fan", post(set_fan))
        .route("/api/v2/printer/temperatures", post(set_temperatures))
        .route("/api/v2/printer/storage/{printer_filename}", delete(delete_printer_storage_file))
        .route("/api/v2/camera/stream-token", post(create_stream_token))
        .route("/api/v2/camera/capture", post(set_camera_capture))
        .route("/api/v2/camera/reset", post(reset_camera))
        .route("/api/v2/filament/slots/{slot_index}", patch(update_filament_slot))
        .route("/api/v2/filament/slots/{slot_index}/feed", post(feed_filament_slot))
        .route("/api/v2/filament/profiles", post(import_filament_profiles).layer(DefaultBodyLimit::disable()))
        .route("/api/v2/filament/profiles/{profile_id}", delete(delete_filament_profile))
        .route("/api/v2/files/{file_id}/content", get(download_file))
        .route("/api/v2/files/{file_id}/geometry", get(get_file_geometry))
        .route("/api/v2/files/{file_id}/toolpath", get(get_file_toolpath))
        .route("/api/v2/jobs/{job_id}/request", get(get_job_request))
        .route("/api/v2/files/{file_id}", delete(delete_file));
    let camera = Router::new().route("/api/v2/camera/stream", get(get_camera_stream));
    let stream = Router::new().route("/api/v2/stream", get(sse::stream_updates));
    protect(api, state, Access::Api)
        .merge(protect(camera, state, Access::ApiOrStreamToken(StreamTokenScope::Camera)))
        .merge(protect(stream, state, Access::ApiOrStreamToken(StreamTokenScope::Stream)))
}

pub(crate) fn protect(routes: Router<AppState>, state: &AppState, access: Access) -> Router<AppState> {
    routes.route_layer(from_fn_with_state((state.clone(), access), require))
}

fn accepted<T>(value: T) -> Accepted<T> {
    Ok((StatusCode::ACCEPTED, Json(value)))
}

// ----- system ---------------------------------------------------------------

async fn get_health(State(app): App) -> Json<Health> {
    Json(app.core.health())
}

async fn get_system(State(app): App) -> Reply<SystemInfo> {
    Ok(Json(app.core.system_info().await?))
}

async fn get_update_status(State(app): App) -> Reply<UpdateStatus> {
    Ok(Json(app.core.update_status().await?))
}

async fn check_for_update(State(app): App) -> Reply<UpdateStatus> {
    Ok(Json(app.core.check_for_update().await?))
}

async fn get_preferences(State(app): App) -> Reply<Preferences> {
    Ok(Json(app.core.preferences().await?))
}

async fn update_preferences(State(app): App, Body(patch): Body<PreferencesPatch>) -> Reply<Preferences> {
    Ok(Json(app.core.update_preferences(patch).await?))
}

// ----- printer --------------------------------------------------------------

async fn get_printer_state(State(app): App) -> Json<PrinterState> {
    Json((*app.core.printer_state()).clone())
}

async fn set_light(State(app): App, Body(request): Body<LightRequest>) -> Accepted<CommandAccepted> {
    accepted(app.core.set_light(request).await?)
}

async fn set_fan(State(app): App, Body(request): Body<FanRequest>) -> Accepted<CommandAccepted> {
    accepted(app.core.set_fan(request).await?)
}

async fn set_speed_mode(State(app): App, Body(request): Body<SpeedModeRequest>) -> Accepted<CommandAccepted> {
    accepted(app.core.set_speed_mode(request).await?)
}

async fn set_temperatures(State(app): App, Body(request): Body<TemperaturesRequest>) -> Accepted<CommandAccepted> {
    accepted(app.core.set_temperatures(request).await?)
}

async fn list_printer_storage(State(app): App) -> Reply<PrinterStorage> {
    Ok(Json(app.core.printer_storage().await?))
}

async fn delete_printer_storage_file(State(app): App, Path1(name): Path1<String>) -> Result<StatusCode, ApiError> {
    app.core.delete_printer_storage_file(name).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- camera ---------------------------------------------------------------

async fn get_camera_status(State(app): App) -> Json<CameraStatus> {
    Json(app.core.camera_status())
}

#[derive(Deserialize)]
struct SnapshotQuery {
    #[serde(default = "default_max_age_ms")]
    max_age_ms: u64,
}

fn default_max_age_ms() -> u64 {
    10_000
}

async fn get_camera_snapshot(State(app): App, Query(query): Query<SnapshotQuery>) -> Result<Response, ApiError> {
    if !(500..=60_000).contains(&query.max_age_ms) {
        return Err(ApiError::invalid("/max_age_ms", "must be between 500 and 60000"));
    }
    let frame = app.core.camera_snapshot(Duration::from_millis(query.max_age_ms)).await?;
    let headers = [
        (header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (HeaderName::from_static("x-frame-age-ms"), HeaderValue::from(frame.age.as_millis() as u64)),
    ];
    Ok((headers, frame.jpeg).into_response())
}

/// Motion JPEG. The core has seen a frame before this answers `200`.
async fn get_camera_stream(State(app): App) -> Result<Response, ApiError> {
    let frames = BroadcastStream::new(app.core.camera_stream().await?);
    // A viewer that lags misses frames instead of delaying the others.
    let parts = frames.filter_map(|frame| async { frame.ok() }).flat_map(|jpeg: Bytes| {
        let head = format!("--kobraxframe\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", jpeg.len());
        futures::stream::iter([Bytes::from(head), jpeg, Bytes::from_static(b"\r\n")].map(Ok::<_, Infallible>))
    });
    let headers =
        [(header::CONTENT_TYPE, "multipart/x-mixed-replace;boundary=kobraxframe"), (header::CACHE_CONTROL, "no-store")];
    Ok((headers, HttpBody::from_stream(parts)).into_response())
}

async fn create_stream_token(
    State(app): App,
    Body(request): Body<StreamTokenRequest>,
) -> (StatusCode, Json<StreamToken>) {
    (StatusCode::CREATED, Json(app.auth.mint_stream_token(request.scope, app.clock.now())))
}

async fn set_camera_capture(State(app): App, Body(request): Body<CameraCaptureRequest>) -> Reply<CameraStatus> {
    Ok(Json(app.core.set_camera_capture(request.enabled).await?))
}

async fn reset_camera(State(app): App) -> Json<CameraStatus> {
    Json(app.core.reset_camera())
}

// ----- filament -------------------------------------------------------------

async fn list_filament_slots(State(app): App) -> Json<FilamentSlots> {
    Json(app.core.filament_slots())
}

async fn update_filament_slot(
    State(app): App,
    Path1(index): Path1<u8>,
    Body(update): Body<SlotUpdate>,
) -> Accepted<FilamentSlot> {
    accepted(app.core.update_filament_slot(index, update).await?)
}

async fn feed_filament_slot(
    State(app): App,
    Path1(index): Path1<u8>,
    Body(request): Body<FeedRequest>,
) -> Accepted<CommandAccepted> {
    accepted(app.core.feed_filament_slot(index, request.direction).await?)
}

async fn list_filament_profiles(
    State(app): App,
    Query(query): Query<FilamentProfilesQuery>,
) -> Reply<FilamentProfiles> {
    Ok(Json(app.core.filament_profiles(query).await?))
}

async fn import_filament_profiles(
    State(app): App,
    form: Multipart,
) -> Result<(StatusCode, Json<ProfileImport>), ApiError> {
    let upload = Form::receive(form, &app.core.staging_dir(), PROFILES_LIMIT).await?.upload()?;
    Ok((StatusCode::CREATED, Json(app.core.import_filament_profiles(upload).await?)))
}

async fn delete_filament_profile(State(app): App, Path1(id): Path1<String>) -> Result<StatusCode, ApiError> {
    app.core.delete_filament_profile(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- files ----------------------------------------------------------------

async fn list_files(State(app): App, Query(query): Query<FilesQuery>) -> Reply<FilesPage> {
    Ok(Json(app.core.list_files(query).await?))
}

async fn upload_file(State(app): App, form: Multipart) -> Result<Response, ApiError> {
    let upload = Form::receive(form, &app.core.staging_dir(), UPLOAD_LIMIT).await?.upload()?;
    let outcome = app.core.upload_file(upload).await?;
    if !outcome.created {
        return Ok(Json(outcome.file).into_response());
    }
    let location = [(header::LOCATION, format!("/api/v2/files/{}", outcome.file.id))];
    Ok((StatusCode::CREATED, location, Json(outcome.file)).into_response())
}

async fn get_file(State(app): App, Path1(id): Path1<FileId>) -> Reply<StoredFile> {
    Ok(Json(app.core.get_file(id).await?))
}

async fn delete_file(State(app): App, Path1(id): Path1<FileId>) -> Result<StatusCode, ApiError> {
    app.core.delete_file(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What a file id names never changes.
const FOREVER: (HeaderName, &str) = (header::CACHE_CONTROL, "private, max-age=31536000, immutable");
const BINARY: (HeaderName, &str) = (header::CONTENT_TYPE, "application/octet-stream");

async fn get_file_thumbnail(State(app): App, Path1(id): Path1<FileId>) -> Result<impl IntoResponse, ApiError> {
    let png = app.core.file_thumbnail(id).await?;
    Ok(([(header::CONTENT_TYPE, "image/png"), FOREVER], png))
}

async fn get_file_geometry(State(app): App, Path1(id): Path1<FileId>) -> Result<impl IntoResponse, ApiError> {
    Ok(([BINARY, FOREVER], app.core.file_geometry(id).await?))
}

async fn get_file_toolpath(State(app): App, Path1(id): Path1<FileId>) -> Result<impl IntoResponse, ApiError> {
    Ok(([BINARY, FOREVER], app.core.file_toolpath(id).await?))
}

async fn download_file(State(app): App, Path1(id): Path1<FileId>) -> Result<Response, ApiError> {
    let content = app.core.file_content(id).await?;
    let file = tokio::fs::File::open(&content.path).await.map_err(|error| {
        tracing::error!(%error, path = %content.path.display(), "a stored file cannot be opened");
        ApiError::new(ProblemCode::InternalError, "the stored file cannot be opened")
    })?;
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
        (header::CONTENT_LENGTH, content.size_bytes.to_string()),
        (header::CONTENT_DISPOSITION, attachment(&content.filename)),
    ];
    Ok((headers, HttpBody::from_stream(ReaderStream::new(file))).into_response())
}

/// `Content-Disposition` for any file name (RFC 5987).
fn attachment(filename: &str) -> String {
    let encoded = filename.bytes().map(|b| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
        _ => format!("%{b:02X}"),
    });
    format!("attachment; filename*=UTF-8''{}", encoded.collect::<String>())
}

async fn list_presets(State(app): App) -> Json<PresetCatalog> {
    Json(app.core.presets())
}

async fn get_settings(State(app): App) -> Response {
    Json(&*app.core.settings()).into_response()
}

// ----- jobs -----------------------------------------------------------------

async fn list_jobs(State(app): App, Query(query): Query<JobsQuery>) -> Reply<JobsPage> {
    Ok(Json(app.core.list_jobs(query).await?))
}

async fn create_job(State(app): App, Body(request): Body<JobCreate>) -> Result<Response, ApiError> {
    let job = app.core.create_job(app.surface, request).await?;
    let location = [(header::LOCATION, format!("/api/v2/jobs/{}", job.id))];
    Ok((StatusCode::CREATED, location, Json(job)).into_response())
}

async fn get_job(State(app): App, Path1(id): Path1<JobId>) -> Result<Response, ApiError> {
    let body = serde_json::to_vec(&app.core.get_job(id).await?).expect("a job serializes");
    let etag = format!("\"{}\"", URL_SAFE_NO_PAD.encode(&Sha256::digest(&body)[..12]));
    Ok(([(header::CONTENT_TYPE, "application/json".to_owned()), (header::ETAG, etag)], body).into_response())
}

async fn get_job_request(State(app): App, Path1(id): Path1<JobId>) -> Reply<JobCreate> {
    Ok(Json(app.core.job_request(id).await?))
}

async fn get_job_preview(State(app): App, Path1(id): Path1<JobId>) -> Result<impl IntoResponse, ApiError> {
    Ok(([(header::CONTENT_TYPE, "image/png")], app.core.job_preview(id).await?))
}

async fn send_job(State(app): App, Path1(id): Path1<JobId>) -> Accepted<Job> {
    accepted(app.core.send_job(app.surface, id).await?)
}

/// A missing confirmation is reported before any other field error, so the
/// caller learns first that a person has to check the bed.
async fn print_job(State(app): App, Path1(id): Path1<JobId>, Body(body): Body<Value>) -> Accepted<Job> {
    let confirmed = |flag: &str| body["confirmation"][flag] == Value::Bool(true);
    if !(confirmed("bed_clear") && confirmed("plate_in_place")) {
        let message = "someone must confirm that the bed is clear and the plate is in place";
        return Err(ApiError::new(ProblemCode::ConfirmationRequired, message));
    }
    let request: PrintRequest = serde_json::from_value(body).map_err(|e| ApiError::invalid("", e.to_string()))?;
    accepted(app.core.print_job(app.surface, id, request).await?)
}

async fn pause_job(State(app): App, Path1(id): Path1<JobId>) -> Accepted<Job> {
    accepted(app.core.pause_job(app.surface, id).await?)
}

async fn resume_job(State(app): App, Path1(id): Path1<JobId>) -> Accepted<Job> {
    accepted(app.core.resume_job(app.surface, id).await?)
}

async fn cancel_job(State(app): App, Path1(id): Path1<JobId>, Body(request): Body<CancelRequest>) -> Accepted<Job> {
    accepted(app.core.cancel_job(app.surface, id, request).await?)
}

async fn discard_job(State(app): App, Path1(id): Path1<JobId>, Body(request): Body<DiscardRequest>) -> Reply<Job> {
    Ok(Json(app.core.discard_job(app.surface, id, request).await?))
}

// ----- events ---------------------------------------------------------------

async fn list_events(State(app): App, Query(query): Query<Vec<(String, String)>>) -> Reply<EventsPage> {
    Ok(Json(app.core.events_page(events_query(query)?).await?))
}

/// By hand because `type` may repeat.
fn events_query(pairs: Vec<(String, String)>) -> Result<EventsQuery, ApiError> {
    fn parse<T: FromStr<Err: Display>>(name: &str, value: &str) -> Result<T, ApiError> {
        value.parse().map_err(|e: T::Err| ApiError::invalid(&format!("/{name}"), e.to_string()))
    }
    let mut query = EventsQuery::default();
    for (name, value) in pairs {
        match name.as_str() {
            "after" => query.after = Some(value),
            "start" => query.start = parse(&name, &value)?,
            "limit" => query.limit = parse(&name, &value)?,
            "type" => query.types.push(parse(&name, &value)?),
            "origin" => query.origin = parse(&name, &value)?,
            "job_id" => query.job_id = Some(parse(&name, &value)?),
            "include_cleared" => query.include_cleared = parse(&name, &value)?,
            "max_age_ms" => query.max_age_ms = Some(parse(&name, &value)?),
            _ => return Err(ApiError::invalid(&format!("/{name}"), "is not a parameter")),
        }
    }
    Ok(query)
}

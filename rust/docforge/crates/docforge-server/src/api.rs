use std::convert::Infallible;
use std::path::Path;

use axum::body::{to_bytes, Body};
use axum::extract::{Path as RoutePath, Query, Request, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE, HOST, ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{middleware, Json, Router};
use docforge_core::{load_raster_page, DocumentSpec, ImageRef, Meta, PageSpec, Signature};
use futures_util::stream;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::jobs::{self, JobTask};
use crate::state::{
    now_ms, random_id, validate_id, AppSettings, AppState, DocumentRecord, JobRecord,
    RevisionRecord, UploadRecord,
};

const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;
const MAX_MULTIPART_BYTES: usize = MAX_UPLOAD_BYTES + 64 * 1024;
const MAX_TEXT_BYTES: usize = 256 * 1024;

/// Registers the local HTTP API. Only `/health`, the SPA, and session exchange
/// are public; every other `/api/*` route requires the installation token.
pub(crate) fn api_router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/system", get(system))
        .route("/state", get(app_state))
        .route("/settings", patch(update_settings))
        .route("/uploads", get(list_uploads).post(create_upload))
        .route("/uploads/{id}", delete(delete_upload))
        .route("/documents", get(list_documents))
        .route("/documents/{id}", get(get_document).patch(patch_document))
        .route("/documents/{id}/structure", post(edit_structure))
        .route("/documents/{id}/figures", post(add_figure))
        .route("/documents/{id}/ocr", post(recognize_document_regions))
        .route("/documents/{id}/figures/{block_id}", get(figure_image))
        .route("/documents/{id}/pages/{page}/image", get(document_image))
        .route("/documents/{id}/revisions", get(list_revisions))
        .route("/documents/{id}/revisions/{revision_id}", get(get_revision))
        .route(
            "/documents/{id}/revisions/{revision_id}/restore",
            post(restore_revision),
        )
        .route("/documents/{id}/export", post(export_document))
        .route("/jobs", get(list_jobs).post(create_job))
        .route("/jobs/{id}", get(get_job))
        .route("/jobs/{id}/cancel", post(cancel_job))
        .route("/jobs/{id}/result", get(job_result))
        .route("/jobs/{id}/download", get(download_job_file))
        .route("/jobs/{id}/events", get(job_events))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));
    let public = Router::new().route("/session", post(create_session));

    Router::new()
        .merge(public)
        .merge(protected)
        .with_state(state)
}

/// Error value returned by a local API handler.
#[derive(Debug)]
pub(crate) struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    fn internal(error: impl std::fmt::Display) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Serialize)]
pub(crate) struct HealthResponse {
    status: &'static str,
    application: &'static str,
    version: &'static str,
}

pub(crate) async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        application: "DocForge",
        version: crate::VERSION,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionRequest {
    token: String,
}

async fn create_session(
    State(state): State<AppState>,
    Json(body): Json<SessionRequest>,
) -> Response {
    if !constant_time_eq(&state.inner.token, &body.token) {
        return ApiError::new(StatusCode::UNAUTHORIZED, "invalid local access token")
            .into_response();
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    let cookie = format!(
        "docforge_session={}; Path=/; HttpOnly; SameSite=Strict",
        state.inner.token
    );
    match HeaderValue::from_bytes(cookie.as_bytes()) {
        Ok(value) => {
            response.headers_mut().insert(SET_COOKIE, value);
            response
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

pub(crate) async fn require_auth(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers();
    let header_auth = request_has_header_token(headers, &state.inner.token);
    let cookie_auth = request_has_cookie_token(headers, &state.inner.token);
    let safe_method = request.method() == axum::http::Method::GET
        || request.method() == axum::http::Method::HEAD
        || request.method() == axum::http::Method::OPTIONS;
    if header_auth || (cookie_auth && (safe_method || request_has_same_origin(headers))) {
        next.run(request).await
    } else {
        ApiError::new(StatusCode::UNAUTHORIZED, "authentication required").into_response()
    }
}

fn request_has_header_token(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get("x-docforge-token")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| constant_time_eq(expected, value))
        || headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|value| constant_time_eq(expected, value))
}

fn request_has_cookie_token(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .into_iter()
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().strip_prefix("docforge_session="))
        .any(|value| constant_time_eq(expected, value))
}

fn request_has_same_origin(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(HOST).and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let Some(origin) = headers
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<axum::http::Uri>().ok())
    else {
        return false;
    };
    origin.scheme_str() == Some("http")
        && origin
            .authority()
            .is_some_and(|authority| authority.as_str().eq_ignore_ascii_case(host))
}

fn constant_time_eq(expected: &str, supplied: &str) -> bool {
    let left = expected.as_bytes();
    let right = supplied.as_bytes();
    let mut difference = left.len() ^ right.len();
    let count = left.len().max(right.len());
    for index in 0..count {
        let a = left.get(index).copied().unwrap_or_default();
        let b = right.get(index).copied().unwrap_or_default();
        difference |= usize::from(a ^ b);
    }
    difference == 0
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolAvailability {
    tesseract: bool,
    soffice: bool,
    epubcheck: bool,
    java: bool,
    cyrillic_font: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemResponse {
    application: &'static str,
    version: &'static str,
    ocr_engine: String,
    tools: ToolAvailability,
}

async fn system() -> Json<SystemResponse> {
    let font = docforge_core::find_cyrillic_font();
    Json(SystemResponse {
        application: "DocForge",
        version: crate::VERSION,
        ocr_engine: docforge_core::ocr::selected_ocr_engine(),
        tools: ToolAvailability {
            tesseract: executable_available("tesseract"),
            soffice: executable_available("soffice"),
            epubcheck: executable_available("epubcheck"),
            java: executable_available("java"),
            cyrillic_font: font.map(|path| path.to_string_lossy().into_owned()),
        },
    })
}

fn executable_available(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    #[cfg(windows)]
    let extensions = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
        .split(';')
        .map(str::to_string)
        .collect::<Vec<_>>();
    #[cfg(not(windows))]
    let extensions = [String::new()];

    std::env::split_paths(&path).any(|directory| {
        extensions.iter().any(|extension| {
            let candidate = directory.join(format!("{program}{extension}"));
            candidate.is_file()
        })
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DocumentSummary {
    id: String,
    name: String,
    kind: String,
    title: String,
    language: String,
    page_count: usize,
    block_count: usize,
    created_at: u64,
    updated_at: u64,
}

impl From<&DocumentRecord> for DocumentSummary {
    fn from(document: &DocumentRecord) -> Self {
        Self {
            id: document.id.clone(),
            name: document.name.clone(),
            kind: document.kind.clone(),
            title: document.title.clone(),
            language: document.language.clone(),
            page_count: document.page_count,
            block_count: document.block_count,
            created_at: document.created_at,
            updated_at: document.updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStateResponse {
    version: &'static str,
    settings: AppSettings,
    documents: Vec<DocumentSummary>,
    jobs: Vec<JobRecord>,
}

async fn app_state(State(state): State<AppState>) -> Json<AppStateResponse> {
    let documents = state.documents().await;
    let jobs = state.jobs().await;
    Json(AppStateResponse {
        version: crate::VERSION,
        settings: state.settings().await,
        documents: documents
            .iter()
            .take(8)
            .map(DocumentSummary::from)
            .collect(),
        jobs: jobs.into_iter().take(8).collect(),
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsResponse {
    settings: AppSettings,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateSettingsRequest {
    default_language: String,
}

fn validate_language(language: &str) -> ApiResult<()> {
    if language.trim().is_empty() || language.len() > 64 || language.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "language must be a short non-empty string without control characters",
        ));
    }
    Ok(())
}

async fn update_settings(
    State(state): State<AppState>,
    Json(body): Json<UpdateSettingsRequest>,
) -> ApiResult<Json<SettingsResponse>> {
    let language = body.default_language.trim();
    validate_language(language)?;
    let settings = AppSettings {
        default_language: language.to_string(),
    };
    state
        .save_settings(settings.clone())
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(SettingsResponse { settings }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UploadSummary {
    id: String,
    name: String,
    extension: String,
    size: u64,
    created_at: u64,
    document_id: Option<String>,
}

impl From<&UploadRecord> for UploadSummary {
    fn from(upload: &UploadRecord) -> Self {
        Self {
            id: upload.id.clone(),
            name: upload.name.clone(),
            extension: upload.extension.clone(),
            size: upload.size,
            created_at: upload.created_at,
            document_id: upload.document_id.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UploadResponse {
    upload: UploadSummary,
    document: Option<DocumentSummary>,
}

async fn list_uploads(State(state): State<AppState>) -> Json<Value> {
    let uploads = state.uploads().await;
    Json(json!({
        "uploads": uploads.iter().map(UploadSummary::from).collect::<Vec<_>>()
    }))
}

async fn delete_upload(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<StatusCode> {
    validate_id(&id).map_err(|_| ApiError::not_found("upload not found"))?;
    let _edit_guard = state.inner.document_edits.lock().await;
    let upload = state
        .upload(&id)
        .await
        .ok_or_else(|| ApiError::not_found("upload not found"))?;
    let source_path = state
        .inner
        .store
        .upload_file(&upload)
        .map_err(ApiError::internal)?;
    let source_path_string = source_path.to_string_lossy().replace('\\', "/");
    let documents = state.documents().await;
    let linked_document_ids = documents
        .iter()
        .filter(|document| document.source_upload_id.as_deref() == Some(id.as_str()))
        .map(|document| document.id.clone())
        .collect::<std::collections::HashSet<_>>();
    let active_job = state.jobs().await.into_iter().any(|job| {
        if !matches!(job.status.as_str(), "queued" | "running") {
            return false;
        }
        job.input.get("uploadId").and_then(Value::as_str) == Some(id.as_str())
            || ["aId", "bId"].iter().any(|field| {
                job.input
                    .get(field)
                    .and_then(Value::as_str)
                    .is_some_and(|document_id| linked_document_ids.contains(document_id))
            })
    });
    if active_job {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "upload is being used by an active job",
        ));
    }

    if upload.document_id.is_some() {
        for mut document in documents
            .into_iter()
            .filter(|document| document.source_upload_id.as_deref() == Some(id.as_str()))
        {
            document.source_upload_id = None;
            document.spec.meta.source_path = None;
            for page in &mut document.spec.pages {
                if page
                    .image
                    .as_ref()
                    .is_some_and(|image| image.path == source_path_string)
                {
                    page.image = None;
                }
            }
            document.updated_at = now_ms().max(document.updated_at.saturating_add(1));
            state
                .save_document(document)
                .await
                .map_err(ApiError::internal)?;
        }
    }
    let directory = state
        .inner
        .store
        .upload_dir(&id)
        .map_err(ApiError::internal)?;
    tokio::fs::remove_dir_all(directory)
        .await
        .map_err(ApiError::internal)?;
    state.inner.uploads.write().await.remove(&id);
    Ok(StatusCode::NO_CONTENT)
}

struct UploadPart {
    filename: String,
    bytes: Vec<u8>,
    language: Option<String>,
}

async fn create_upload(
    State(state): State<AppState>,
    request: Request,
) -> ApiResult<(StatusCode, Json<UploadResponse>)> {
    let content_type = request
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::bad_request("Content-Type must be multipart/form-data"))?;
    let boundary = multipart_boundary(content_type)
        .ok_or_else(|| ApiError::bad_request("multipart boundary is missing or invalid"))?;
    let body = to_bytes(request.into_body(), MAX_MULTIPART_BYTES)
        .await
        .map_err(|error| ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, error.to_string()))?;
    let part = parse_multipart(&body, &boundary)?;
    if part.bytes.is_empty() {
        return Err(ApiError::bad_request("uploaded file is empty"));
    }
    if part.bytes.len() > MAX_UPLOAD_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "uploaded file exceeds the 64 MiB limit",
        ));
    }

    let name = safe_display_name(&part.filename);
    let extension = file_extension(&name)
        .ok_or_else(|| ApiError::bad_request("file name must include a supported extension"))?;
    validate_upload_extension(&extension)?;
    let default_language = state.settings().await.default_language;
    let language = part
        .language
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or(default_language);
    validate_language(&language)?;
    let (upload, document) = persist_upload(&state, name, extension, part.bytes, language).await?;

    Ok((
        StatusCode::CREATED,
        Json(UploadResponse {
            upload: UploadSummary::from(&upload),
            document: Some(DocumentSummary::from(&document)),
        }),
    ))
}

fn validate_upload_extension(extension: &str) -> ApiResult<()> {
    if matches!(
        extension,
        "pdf" | "docx" | "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp"
    ) {
        Ok(())
    } else {
        Err(ApiError::bad_request(
            "supported uploads are PDF, DOCX, PNG, JPEG, TIFF, BMP and WebP",
        ))
    }
}

async fn persist_upload(
    state: &AppState,
    name: String,
    extension: String,
    bytes: Vec<u8>,
    language: String,
) -> ApiResult<(UploadRecord, DocumentRecord)> {
    let upload_id = random_id().map_err(ApiError::internal)?;
    let document_id = random_id().map_err(ApiError::internal)?;
    let created_at = now_ms();
    let upload = UploadRecord {
        id: upload_id,
        name: name.clone(),
        extension: extension.clone(),
        size: bytes.len() as u64,
        created_at,
        document_id: Some(document_id.clone()),
    };
    let upload_path = state
        .inner
        .store
        .upload_file(&upload)
        .map_err(ApiError::internal)?;
    state
        .inner
        .store
        .write_bytes(&upload_path, &bytes)
        .map_err(ApiError::internal)?;

    let parse_path = upload_path.clone();
    let parse_extension = extension.clone();
    let parse_language = language;
    let mut parsed = tokio::task::spawn_blocking(move || {
        parse_uploaded_document(&parse_path, &parse_extension, &parse_language)
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(|error| {
        if let Ok(directory) = state.inner.store.upload_dir(&upload.id) {
            let _ = std::fs::remove_dir_all(directory);
        }
        ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error)
    })?;
    parsed.title = filename_title(&name);

    let image_source = matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp"
    );
    let document = DocumentRecord {
        id: document_id,
        name,
        kind: if image_source {
            "image".to_string()
        } else {
            extension
        },
        title: parsed.title.clone(),
        language: parsed.language.clone(),
        created_at,
        updated_at: created_at,
        page_count: parsed.page_count(),
        block_count: parsed.block_count(),
        source_upload_id: Some(upload.id.clone()),
        spec: parsed,
    };
    state
        .save_upload(upload.clone())
        .await
        .map_err(ApiError::internal)?;
    state
        .save_document(document.clone())
        .await
        .map_err(ApiError::internal)?;
    Ok((upload, document))
}

/// Imports a local file into a server data store for `docforge edit`.
pub(crate) async fn import_local_file(state: &AppState, path: &Path) -> Result<String, String> {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .ok_or_else(|| "input path has no file name".to_string())?;
    let name = safe_display_name(&name);
    let extension = file_extension(&name).ok_or_else(|| {
        "file name must have a supported extension (PDF, DOCX or raster image)".to_string()
    })?;
    validate_upload_extension(&extension).map_err(|error| error.message)?;
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if bytes.is_empty() {
        return Err("input file is empty".to_string());
    }
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err("input exceeds the 64 MiB upload limit".to_string());
    }
    let language = state.settings().await.default_language;
    let (_, document) = persist_upload(state, name, extension, bytes, language)
        .await
        .map_err(|error| error.message)?;
    Ok(document.id)
}

fn parse_uploaded_document(
    path: &Path,
    extension: &str,
    language: &str,
) -> Result<DocumentSpec, String> {
    match extension {
        "pdf" => docforge_core::extract_pdf(path, language).map_err(|error| error.to_string()),
        "docx" => docforge_core::read_docx(path, language).map_err(|error| error.to_string()),
        _ => {
            let image = load_raster_page(path).map_err(|error| error.to_string())?;
            let title = path
                .file_stem()
                .map(|value| value.to_string_lossy().into_owned())
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "Raster image".to_string());
            let mut document = DocumentSpec::new(title, language);
            let mut page = PageSpec::new(0, image.width() as f32, image.height() as f32);
            page.image = Some(ImageRef::new(
                path.to_string_lossy().into_owned(),
                image.width(),
                image.height(),
            ));
            document.pages.push(page);
            document.meta = Meta::new(path.to_string_lossy().into_owned(), 1);
            Ok(document)
        }
    }
}

fn multipart_boundary(content_type: &str) -> Option<String> {
    let mut pieces = content_type.split(';');
    if !pieces
        .next()?
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
    {
        return None;
    }
    let boundary = pieces.find_map(|piece| {
        let (name, value) = piece.trim().split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("boundary")
            .then(|| value.trim().trim_matches('"').to_string())
    })?;
    if boundary.is_empty()
        || boundary.len() > 70
        || !boundary
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some(boundary)
}

fn parse_multipart(body: &[u8], boundary: &str) -> ApiResult<UploadPart> {
    let marker = format!("--{boundary}");
    let marker_bytes = marker.as_bytes();
    let mut cursor = 0;
    let mut file: Option<UploadPart> = None;
    let mut language: Option<String> = None;

    while let Some(relative) = find_bytes(&body[cursor..], marker_bytes) {
        let marker_start = cursor + relative;
        let mut position = marker_start + marker_bytes.len();
        if body.get(position..position + 2) == Some(b"--") {
            break;
        }
        if body.get(position..position + 2) != Some(b"\r\n") {
            return Err(ApiError::bad_request("malformed multipart delimiter"));
        }
        position += 2;
        let headers_end = find_bytes(&body[position..], b"\r\n\r\n")
            .map(|offset| position + offset)
            .ok_or_else(|| ApiError::bad_request("multipart part is missing headers"))?;
        let headers = std::str::from_utf8(&body[position..headers_end])
            .map_err(|_| ApiError::bad_request("multipart headers are not UTF-8"))?;
        let data_start = headers_end + 4;
        let delimiter = format!("\r\n{marker}");
        let data_end = find_bytes(&body[data_start..], delimiter.as_bytes())
            .map(|offset| data_start + offset)
            .ok_or_else(|| ApiError::bad_request("multipart part is unterminated"))?;
        let disposition = headers
            .lines()
            .find(|line| {
                line.to_ascii_lowercase()
                    .starts_with("content-disposition:")
            })
            .ok_or_else(|| ApiError::bad_request("multipart part has no Content-Disposition"))?;
        let (field_name, filename) = parse_disposition(disposition);
        let data = &body[data_start..data_end];
        match (field_name.as_deref(), filename) {
            (Some("file"), Some(filename)) => {
                file = Some(UploadPart {
                    filename,
                    bytes: data.to_vec(),
                    language: None,
                });
            }
            (Some("language"), _) => {
                language = Some(
                    std::str::from_utf8(data)
                        .map_err(|_| ApiError::bad_request("language field is not UTF-8"))?
                        .to_string(),
                );
            }
            _ => {}
        }
        cursor = data_end + 2;
    }

    let mut file = file.ok_or_else(|| ApiError::bad_request("multipart form is missing file"))?;
    file.language = language;
    Ok(file)
}

fn parse_disposition(header: &str) -> (Option<String>, Option<String>) {
    let mut name = None;
    let mut filename = None;
    for parameter in header.split(';').skip(1) {
        let Some((key, value)) = parameter.trim().split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').replace("\\\"", "\"");
        match key.trim().to_ascii_lowercase().as_str() {
            "name" => name = Some(value),
            "filename" => filename = Some(value),
            _ => {}
        }
    }
    (name, filename)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn safe_display_name(input: &str) -> String {
    let base = input.rsplit(['/', '\\']).next().unwrap_or(input).trim();
    let mut result = String::new();
    for character in base.chars().take(180) {
        if character.is_control() {
            result.push('_');
        } else {
            result.push(character);
        }
    }
    let result = result.trim_matches([' ', '.']).to_string();
    if result.is_empty() || result == "." || result == ".." {
        "upload.bin".to_string()
    } else {
        result
    }
}

fn file_extension(name: &str) -> Option<String> {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
}

pub(crate) fn filename_title(name: &str) -> String {
    let title = Path::new(name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .trim();
    if title.is_empty() {
        "Документ".to_string()
    } else {
        title.to_string()
    }
}

async fn list_documents(State(state): State<AppState>) -> Json<Value> {
    let documents = state.documents().await;
    Json(json!({
        "documents": documents.iter().map(DocumentSummary::from).collect::<Vec<_>>()
    }))
}

async fn get_document(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Json<Value>> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    let document = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    Ok(Json(json!({ "document": document })))
}

async fn document_image(
    State(state): State<AppState>,
    RoutePath((id, index)): RoutePath<(String, usize)>,
) -> ApiResult<Response> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    let document = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    let page = document
        .spec
        .pages
        .get(index)
        .ok_or_else(|| ApiError::not_found("page not found"))?;
    let path = page
        .image
        .as_ref()
        .map(|image| image.path.clone())
        .or_else(|| {
            if document.kind == "pdf" {
                document.spec.meta.source_path.clone()
            } else {
                None
            }
        })
        .ok_or_else(|| ApiError::not_found("no source image"))?;
    let is_pdf = page.image.is_none();
    let source_index = page.source_page_index.unwrap_or(index);
    let rotation = page.rotation_quarters;
    let path =
        std::fs::canonicalize(path).map_err(|_| ApiError::not_found("source image not found"))?;
    if !path.starts_with(state.data_dir()) {
        return Err(ApiError::not_found("source image not found"));
    }
    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let image = if is_pdf {
            docforge_core::render_page(&path, source_index, 1400).map_err(|e| e.to_string())?
        } else {
            load_raster_page(&path).map_err(|e| e.to_string())?
        };
        let mut bytes = std::io::Cursor::new(Vec::new());
        docforge_core::editor::rotate_source_image(image, rotation)
            .resize(1600, 2200, image::imageops::FilterType::Triangle)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        Ok(bytes.into_inner())
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::internal)?;
    Ok(([(CONTENT_TYPE, "image/png")], bytes).into_response())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockEdit {
    block_id: String,
    text: Option<String>,
    cells: Option<Vec<String>>,
    bold: Option<bool>,
    italic: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignatureEdit {
    page: usize,
    signature: Option<Signature>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchDocumentRequest {
    base_updated_at: Option<u64>,
    #[serde(default)]
    edits: Vec<BlockEdit>,
    #[serde(default)]
    signatures: Vec<SignatureEdit>,
    title: Option<String>,
    note: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PatchDocumentResponse {
    document: DocumentRecord,
    applied: usize,
    revision_id: Option<String>,
}

async fn patch_document(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    Json(body): Json<PatchDocumentRequest>,
) -> ApiResult<Json<PatchDocumentResponse>> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    if body.edits.len() > 10_000 {
        return Err(ApiError::bad_request("too many block edits"));
    }
    let _edit_guard = state.inner.document_edits.lock().await;
    let old = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    check_document_version(&old, body.base_updated_at)?;
    let mut updated = old.clone();
    let mut applied = 0_usize;
    let mut seen = std::collections::HashSet::new();
    for edit in body.edits {
        let valid_text = |text: &str| {
            text.len() <= MAX_TEXT_BYTES
                && !text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        };
        if edit.text.as_ref().is_some_and(|text| !valid_text(text))
            || edit.cells.as_ref().is_some_and(|cells| {
                cells.iter().any(|text| !valid_text(text))
                    || cells.iter().map(String::len).sum::<usize>() > MAX_TEXT_BYTES
            })
        {
            return Err(ApiError::bad_request(
                "block text is too large or contains unsupported control characters",
            ));
        }
        if !seen.insert(edit.block_id.clone()) {
            return Err(ApiError::bad_request("duplicate blockId in edits"));
        }
        let block = updated
            .spec
            .pages
            .iter_mut()
            .flat_map(|page| page.blocks.iter_mut())
            .find(|block| block.id == edit.block_id)
            .ok_or_else(|| ApiError::bad_request(format!("unknown blockId: {}", edit.block_id)))?;
        let before = block.clone();
        if let Some(table) = &mut block.table {
            if let Some(cells) = edit.cells {
                if cells.len() != table.cells.len() {
                    return Err(ApiError::bad_request("cell count must match the table"));
                }
                for (cell, text) in table.cells.iter_mut().zip(cells) {
                    cell.text = text;
                }
            } else if let Some(text) = edit.text {
                if text != block.text {
                    return Err(ApiError::bad_request("edit structured tables by cell"));
                }
            }
            block.text = table.text();
        } else {
            if edit.cells.is_some() {
                return Err(ApiError::bad_request("block is not a structured table"));
            }
            if let Some(text) = edit.text {
                block.text = text;
            }
        }
        if block.text != before.text || edit.bold.is_some() || edit.italic.is_some() {
            let uniform_bold =
                !before.spans.is_empty() && before.spans.iter().all(|span| span.bold);
            let uniform_italic =
                !before.spans.is_empty() && before.spans.iter().all(|span| span.italic);
            if block.text == before.text && !block.spans.is_empty() {
                for span in &mut block.spans {
                    if let Some(bold) = edit.bold {
                        span.bold = bold;
                    }
                    if let Some(italic) = edit.italic {
                        span.italic = italic;
                    }
                }
            } else {
                let mut span = docforge_core::Span::plain(block.text.clone());
                span.bold = edit.bold.unwrap_or(uniform_bold);
                span.italic = edit.italic.unwrap_or(uniform_italic);
                block.spans = vec![span];
            }
        }
        if *block != before {
            applied += 1;
        }
    }
    let mut seen_pages = std::collections::HashSet::new();
    for edit in body.signatures {
        if !seen_pages.insert(edit.page)
            || edit
                .signature
                .as_ref()
                .is_some_and(|signature| !signature.is_valid())
        {
            return Err(ApiError::bad_request("invalid signature or duplicate page"));
        }
        let page = updated
            .spec
            .pages
            .get_mut(edit.page)
            .ok_or_else(|| ApiError::bad_request("unknown signature page"))?;
        if page.signature != edit.signature {
            page.signature = edit.signature;
            applied += 1;
        }
    }
    if let Some(title) = body.title {
        if title.len() > 512 || title.chars().any(char::is_control) {
            return Err(ApiError::bad_request(
                "title is too large or contains control characters",
            ));
        }
        let title = title.trim().to_string();
        if title.is_empty() {
            return Err(ApiError::bad_request("title must not be empty"));
        }
        if updated.title != title || updated.spec.title != title {
            updated.title = title.clone();
            updated.spec.title = title;
            applied += 1;
        }
    }
    if applied == 0 {
        return Ok(Json(PatchDocumentResponse {
            document: old,
            applied: 0,
            revision_id: None,
        }));
    }

    commit_document_edit(
        &state,
        old,
        updated,
        applied,
        body.note.unwrap_or_else(|| "editor update".to_string()),
    )
    .await
}

fn check_document_version(document: &DocumentRecord, expected: Option<u64>) -> ApiResult<()> {
    if expected.is_some_and(|version| version != document.updated_at) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "document changed; reload it before editing",
        ));
    }
    Ok(())
}

async fn commit_document_edit(
    state: &AppState,
    old: DocumentRecord,
    mut updated: DocumentRecord,
    applied: usize,
    note: String,
) -> ApiResult<Json<PatchDocumentResponse>> {
    let revision_id = random_id().map_err(ApiError::internal)?;
    updated.updated_at = now_ms().max(old.updated_at.saturating_add(1));
    updated.block_count = updated.spec.block_count();
    updated.page_count = updated.spec.page_count();
    updated.spec.meta.page_count = updated.page_count;
    let revision = RevisionRecord {
        id: revision_id.clone(),
        document_id: old.id.clone(),
        created_at: updated.updated_at,
        note: note.chars().take(256).collect(),
        edits_count: applied,
        snapshot: old,
    };
    state
        .save_revision(revision)
        .await
        .map_err(ApiError::internal)?;
    state
        .save_document(updated.clone())
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(PatchDocumentResponse {
        document: updated,
        applied,
        revision_id: Some(revision_id),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StructureRequest {
    base_updated_at: u64,
    #[serde(flatten)]
    edit: docforge_core::editor::StructureEdit,
}

async fn edit_structure(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    Json(body): Json<StructureRequest>,
) -> ApiResult<Json<PatchDocumentResponse>> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    let _guard = state.inner.document_edits.lock().await;
    let old = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    check_document_version(&old, Some(body.base_updated_at))?;
    let mut updated = old.clone();
    let block_id = random_id().map_err(ApiError::internal)?;
    docforge_core::editor::apply_structure(&mut updated.spec, body.edit, &format!("b-{block_id}"))
        .map_err(ApiError::bad_request)?;
    if updated.spec == old.spec {
        return Ok(Json(PatchDocumentResponse {
            document: old,
            applied: 0,
            revision_id: None,
        }));
    }
    commit_document_edit(&state, old, updated, 1, "structure edit".into()).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FigureRequest {
    base_updated_at: u64,
    page: usize,
}

async fn add_figure(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    Query(query): Query<FigureRequest>,
    request: Request,
) -> ApiResult<Json<PatchDocumentResponse>> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    let boundary = request
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(multipart_boundary)
        .ok_or_else(|| ApiError::bad_request("multipart image required"))?;
    let body = to_bytes(request.into_body(), 16 * 1024 * 1024)
        .await
        .map_err(|_| ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "image upload exceeds 16 MiB"))?;
    let part = parse_multipart(&body, &boundary)?;
    let (png, width, height) =
        tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, u32, u32), String> {
            let reader = image::ImageReader::new(std::io::Cursor::new(&part.bytes))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let (width, height) = reader.into_dimensions().map_err(|e| e.to_string())?;
            if u64::from(width) * u64::from(height) > 16_000_000 {
                return Err("image dimensions exceed 16 megapixels".into());
            }
            let raster = image::load_from_memory(&part.bytes).map_err(|e| e.to_string())?;
            let mut bytes = std::io::Cursor::new(Vec::new());
            raster
                .write_to(&mut bytes, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            Ok((bytes.into_inner(), width, height))
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::bad_request)?;
    let _guard = state.inner.document_edits.lock().await;
    let old = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    check_document_version(&old, Some(query.base_updated_at))?;
    let mut updated = old.clone();
    let figure_id = random_id().map_err(ApiError::internal)?;
    let path = state
        .inner
        .store
        .figure_file(&id, &figure_id)
        .map_err(ApiError::internal)?;
    docforge_core::editor::insert_figure(
        &mut updated.spec,
        query.page,
        ImageRef::new(path.to_string_lossy(), width, height),
        &format!("b-{figure_id}"),
    )
    .map_err(ApiError::bad_request)?;
    tokio::fs::create_dir_all(path.parent().expect("figure path has parent"))
        .await
        .map_err(ApiError::internal)?;
    tokio::fs::write(&path, png)
        .await
        .map_err(ApiError::internal)?;
    let result = commit_document_edit(&state, old, updated, 1, "figure added".into()).await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(path).await;
    }
    result
}

async fn figure_image(
    State(state): State<AppState>,
    RoutePath((id, block_id)): RoutePath<(String, String)>,
) -> ApiResult<Response> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    let document = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    let block = document
        .spec
        .pages
        .into_iter()
        .flat_map(|page| page.blocks)
        .find(|block| block.id == block_id && block.image.is_some())
        .ok_or_else(|| ApiError::not_found("figure not found"))?;
    let path = std::fs::canonicalize(&block.image.as_ref().expect("figure was selected").path)
        .map_err(|_| ApiError::not_found("figure not found"))?;
    if !path.starts_with(state.data_dir()) {
        return Err(ApiError::not_found("figure not found"));
    }
    let bytes = tokio::task::spawn_blocking(move || docforge_core::editor::figure_png(&block))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    Ok(([(CONTENT_TYPE, "image/png")], bytes).into_response())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecognizeRequest {
    base_updated_at: u64,
    page: Option<usize>,
    block_id: Option<String>,
    #[serde(default)]
    missing_only: bool,
    #[serde(default)]
    enhance: bool,
    language: Option<String>,
    corners: Option<[docforge_core::InkPoint; 4]>,
}

fn ocr_source_image(
    document: &DocumentRecord,
    page_index: usize,
    root: &Path,
) -> Result<image::DynamicImage, String> {
    let page = document.spec.pages.get(page_index).ok_or("unknown page")?;
    let source = page
        .image
        .as_ref()
        .map(|image| image.path.as_str())
        .or_else(|| {
            if document.kind == "pdf" {
                document.spec.meta.source_path.as_deref()
            } else {
                None
            }
        })
        .ok_or("page has no source image")?;
    let path = std::fs::canonicalize(source).map_err(|error| error.to_string())?;
    if !path.starts_with(root) {
        return Err("source image is outside the data directory".into());
    }
    let raster = if page.image.is_some() {
        load_raster_page(&path).map_err(|error| error.to_string())?
    } else {
        let source_width = if page.rotation_quarters % 2 == 0 {
            page.width_pt
        } else {
            page.height_pt
        };
        let pixels = (source_width * 200.0 / 72.0).clamp(1.0, 4000.0) as u16;
        docforge_core::render_page(&path, page.source_page_index.unwrap_or(page_index), pixels)
            .map_err(|error| error.to_string())?
    };
    Ok(docforge_core::editor::rotate_source_image(
        raster,
        page.rotation_quarters,
    ))
}

async fn recognize_document_regions(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    Json(body): Json<RecognizeRequest>,
) -> ApiResult<Json<PatchDocumentResponse>> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    let old = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    check_document_version(&old, Some(body.base_updated_at))?;
    let language = body
        .language
        .clone()
        .unwrap_or_else(|| old.language.clone());
    validate_language(&language)?;
    docforge_core::map_tesseract_languages(&language)
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    let root = state.data_dir().to_path_buf();
    let candidate = old.clone();
    let corrected_path = if body.corners.is_some() {
        if body.missing_only || body.block_id.is_some() {
            return Err(ApiError::bad_request(
                "perspective correction requires a single full page",
            ));
        }
        let asset_id = random_id().map_err(ApiError::internal)?;
        Some(
            state
                .inner
                .store
                .corrected_page_file(&id, &asset_id)
                .map_err(ApiError::internal)?,
        )
    } else {
        None
    };
    let worker_path = corrected_path.clone();
    let (updated, corrected_png) = tokio::task::spawn_blocking(
        move || -> Result<(DocumentRecord, Option<Vec<u8>>), String> {
            let mut candidate = candidate;
            let indices = if body.missing_only {
                candidate
                    .spec
                    .pages
                    .iter()
                    .enumerate()
                    .filter(|(_, page)| {
                        page.blocks.iter().all(|block| block.text.trim().is_empty())
                    })
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>()
            } else {
                vec![body.page.ok_or("page is required")?]
            };
            let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
            let engine = docforge_core::ocr::configured_ocr_engine(None)
                .map_err(|error| error.to_string())?;
            let mut corrected_png = None;
            for index in indices {
                let page = candidate.spec.pages.get(index).ok_or("unknown page")?;
                let selected = if body.missing_only {
                    None
                } else if let Some(id) = &body.block_id {
                    Some(
                        page.blocks
                            .iter()
                            .position(|block| &block.id == id && block.image.is_none())
                            .ok_or("unknown OCR block")?,
                    )
                } else {
                    None
                };
                let region =
                    selected.map_or(docforge_core::BBox::new(0.0, 0.0, 1.0, 1.0), |position| {
                        let bbox = page.blocks[position].bbox;
                        docforge_core::BBox::new(
                            (bbox.x0 - 0.005).max(0.0),
                            (bbox.y0 - 0.005).max(0.0),
                            (bbox.x1 + 0.005).min(1.0),
                            (bbox.y1 + 0.005).min(1.0),
                        )
                    });
                let mut image = ocr_source_image(&candidate, index, &root)?;
                if let Some(corners) = body.corners {
                    if page.signature.is_some()
                        || page.blocks.iter().any(|block| block.image.is_some())
                    {
                        return Err(
                            "correct perspective before adding signatures or figures".into()
                        );
                    }
                    let original_width = image.width();
                    let original_height = image.height();
                    image = docforge_core::perspective::rectify_perspective(&image, corners)?;
                    let mut bytes = std::io::Cursor::new(Vec::new());
                    image
                        .write_to(&mut bytes, image::ImageFormat::Png)
                        .map_err(|error| error.to_string())?;
                    corrected_png = Some(bytes.into_inner());
                    let page = &mut candidate.spec.pages[index];
                    page.width_pt *= image.width() as f32 / original_width as f32;
                    page.height_pt *= image.height() as f32 / original_height as f32;
                    page.image = Some(ImageRef::new(
                        worker_path
                            .as_ref()
                            .expect("corrected path allocated")
                            .to_string_lossy(),
                        image.width(),
                        image.height(),
                    ));
                    page.rotation_quarters = 0;
                    page.perspective_corrected = true;
                    page.deskew_angle_deg = None;
                }
                let path = scratch.path().join(format!("page-{index}.png"));
                let mut recognized = docforge_core::digitize::recognize_region(
                    image,
                    region,
                    index,
                    &language,
                    engine.as_ref(),
                    &path,
                    body.enhance,
                )
                .map_err(|error| error.to_string())?;
                if recognized.iter().all(|block| block.text.trim().is_empty()) {
                    if body.missing_only {
                        continue;
                    } else if body.corners.is_none()
                        || candidate.spec.pages[index]
                            .blocks
                            .iter()
                            .any(|block| !block.text.trim().is_empty())
                    {
                        return Err("OCR found no text; existing blocks were preserved".into());
                    }
                }
                for block in &mut recognized {
                    block.id = format!("b-{}", random_id().map_err(|error| error.to_string())?);
                }
                let page = &mut candidate.spec.pages[index];
                page.layout_edited = true;
                if let Some(position) = selected {
                    page.blocks.splice(position..=position, recognized);
                } else {
                    page.blocks.retain(|block| block.image.is_some());
                    page.blocks.extend(recognized);
                }
            }
            Ok((candidate, corrected_png))
        },
    )
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::bad_request)?;
    let _guard = state.inner.document_edits.lock().await;
    let latest = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    check_document_version(&latest, Some(old.updated_at))?;
    if updated.spec == old.spec {
        return Ok(Json(PatchDocumentResponse {
            document: latest,
            applied: 0,
            revision_id: None,
        }));
    }
    if let (Some(path), Some(png)) = (&corrected_path, corrected_png) {
        tokio::fs::create_dir_all(path.parent().expect("corrected asset has parent"))
            .await
            .map_err(ApiError::internal)?;
        tokio::fs::write(path, png)
            .await
            .map_err(ApiError::internal)?;
    }
    let result = commit_document_edit(&state, latest, updated, 1, "OCR review".into()).await;
    if result.is_err() {
        if let Some(path) = corrected_path {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
    result
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestoreRequest {
    base_updated_at: u64,
}

async fn restore_revision(
    State(state): State<AppState>,
    RoutePath((id, revision_id)): RoutePath<(String, String)>,
    Json(body): Json<RestoreRequest>,
) -> ApiResult<Json<PatchDocumentResponse>> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    validate_id(&revision_id).map_err(|_| ApiError::not_found("revision not found"))?;
    let _guard = state.inner.document_edits.lock().await;
    let old = state
        .document(&id)
        .await
        .ok_or_else(|| ApiError::not_found("document not found"))?;
    check_document_version(&old, Some(body.base_updated_at))?;
    let revision = state
        .revisions(&id)
        .await
        .into_iter()
        .find(|revision| revision.id == revision_id)
        .ok_or_else(|| ApiError::not_found("revision not found"))?;
    let mut updated = old.clone();
    updated.spec = revision.snapshot.spec;
    updated.title = updated.spec.title.clone();
    // Restoring edits must not reattach an upload that the user deleted.
    updated.spec.meta.source_path = old.spec.meta.source_path.clone();
    for page in &mut updated.spec.pages {
        if page
            .image
            .as_ref()
            .is_some_and(|image| !Path::new(&image.path).is_file())
        {
            page.image = None;
        }
    }
    if updated.spec == old.spec {
        return Ok(Json(PatchDocumentResponse {
            document: old,
            applied: 0,
            revision_id: None,
        }));
    }
    commit_document_edit(&state, old, updated, 1, "revision restored".into()).await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RevisionSummary {
    id: String,
    created_at: u64,
    note: String,
    edits_count: usize,
}

async fn list_revisions(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Json<Value>> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    if state.document(&id).await.is_none() {
        return Err(ApiError::not_found("document not found"));
    }
    let revisions = state.revisions(&id).await;
    let summaries = revisions
        .iter()
        .map(|revision| RevisionSummary {
            id: revision.id.clone(),
            created_at: revision.created_at,
            note: revision.note.clone(),
            edits_count: revision.edits_count,
        })
        .collect::<Vec<_>>();
    Ok(Json(
        json!({ "count": summaries.len(), "revisions": summaries }),
    ))
}

async fn get_revision(
    State(state): State<AppState>,
    RoutePath((id, revision_id)): RoutePath<(String, String)>,
) -> ApiResult<Json<Value>> {
    validate_id(&id).map_err(|_| ApiError::not_found("revision not found"))?;
    validate_id(&revision_id).map_err(|_| ApiError::not_found("revision not found"))?;
    let revision = state
        .revisions(&id)
        .await
        .into_iter()
        .find(|revision| revision.id == revision_id)
        .ok_or_else(|| ApiError::not_found("revision not found"))?;
    Ok(Json(json!({ "revision": revision })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportDocumentRequest {
    format: String,
}

async fn export_document(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    Json(body): Json<ExportDocumentRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    validate_id(&id).map_err(|_| ApiError::not_found("document not found"))?;
    if state.document(&id).await.is_none() {
        return Err(ApiError::not_found("document not found"));
    }
    if !matches!(body.format.as_str(), "docx" | "pdf" | "epub" | "pdf_scan") {
        return Err(ApiError::bad_request(
            "format must be docx, pdf, pdf_scan or epub",
        ));
    }
    let job = jobs::enqueue(
        state,
        JobTask::Convert {
            document_id: id,
            target: body.format,
        },
    )
    .await
    .map_err(ApiError::internal)?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "job": job }))))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateJobRequest {
    kind: String,
    document_id: Option<String>,
    target: Option<String>,
    upload_id: Option<String>,
    language: Option<String>,
    dpi: Option<u16>,
    a_id: Option<String>,
    b_id: Option<String>,
    pages: Option<bool>,
}

async fn create_job(
    State(state): State<AppState>,
    Json(body): Json<CreateJobRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let task = match body.kind.as_str() {
        "convert" | "export" => {
            let document_id = body
                .document_id
                .ok_or_else(|| ApiError::bad_request("documentId is required"))?;
            validate_id(&document_id).map_err(|_| ApiError::bad_request("invalid documentId"))?;
            if state.document(&document_id).await.is_none() {
                return Err(ApiError::not_found("document not found"));
            }
            let target = body
                .target
                .ok_or_else(|| ApiError::bad_request("target must be docx, pdf or epub"))?;
            if !matches!(target.as_str(), "docx" | "pdf" | "epub") {
                return Err(ApiError::bad_request("target must be docx, pdf or epub"));
            }
            JobTask::Convert {
                document_id,
                target,
            }
        }
        "digitize" => {
            let upload_id = body
                .upload_id
                .ok_or_else(|| ApiError::bad_request("uploadId is required"))?;
            validate_id(&upload_id).map_err(|_| ApiError::bad_request("invalid uploadId"))?;
            let upload = state
                .upload(&upload_id)
                .await
                .ok_or_else(|| ApiError::not_found("upload not found"))?;
            if upload.extension == "docx" {
                return Err(ApiError::bad_request(
                    "digitization accepts PDF files or raster images, not DOCX",
                ));
            }
            let settings = state.settings().await;
            let language = body.language.unwrap_or(settings.default_language);
            validate_language(&language)?;
            let language = language.trim().to_string();
            let dpi = body.dpi.unwrap_or(docforge_core::DEFAULT_DPI);
            if !(1..=1200).contains(&dpi) {
                return Err(ApiError::bad_request("dpi must be in 1..=1200"));
            }
            JobTask::Digitize {
                upload_id,
                language,
                dpi,
            }
        }
        "compare" => {
            let a_id = body
                .a_id
                .ok_or_else(|| ApiError::bad_request("aId is required"))?;
            let b_id = body
                .b_id
                .ok_or_else(|| ApiError::bad_request("bId is required"))?;
            validate_id(&a_id).map_err(|_| ApiError::bad_request("invalid aId"))?;
            validate_id(&b_id).map_err(|_| ApiError::bad_request("invalid bId"))?;
            if state.document(&a_id).await.is_none() || state.document(&b_id).await.is_none() {
                return Err(ApiError::not_found("document not found"));
            }
            JobTask::Compare {
                a_id,
                b_id,
                pages: body.pages.unwrap_or(false),
            }
        }
        _ => {
            return Err(ApiError::bad_request(
                "kind must be convert, digitize or compare",
            ))
        }
    };

    let job = jobs::enqueue(state, task)
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "job": job }))))
}

async fn list_jobs(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "jobs": state.jobs().await }))
}

async fn get_job(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Json<Value>> {
    validate_id(&id).map_err(|_| ApiError::not_found("job not found"))?;
    let job = state
        .job(&id)
        .await
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    Ok(Json(json!({ "job": job })))
}

async fn cancel_job(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Json<Value>> {
    validate_id(&id).map_err(|_| ApiError::not_found("job not found"))?;
    let job = state.request_job_cancel(&id).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ApiError::not_found(error.to_string())
        } else {
            ApiError::new(StatusCode::CONFLICT, error.to_string())
        }
    })?;
    Ok(Json(json!({ "job": job })))
}

async fn job_result(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Json<Value>> {
    validate_id(&id).map_err(|_| ApiError::not_found("job not found"))?;
    let job = state
        .job(&id)
        .await
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    Ok(Json(json!({ "job": job, "result": job.output })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadQuery {
    file: Option<String>,
    format: Option<String>,
}

async fn download_job_file(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    Query(query): Query<DownloadQuery>,
) -> ApiResult<Response> {
    validate_id(&id).map_err(|_| ApiError::not_found("job not found"))?;
    let job = state
        .job(&id)
        .await
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    let Some(file) = job.files.iter().find(|file| {
        query.file.as_deref().is_some_and(|name| file.name == name)
            || query.format.as_deref().is_some_and(|format| {
                Path::new(&file.name)
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case(format))
            })
    }) else {
        return Err(ApiError::not_found("job file not found"));
    };
    let path = state
        .inner
        .store
        .job_output_file(&id, &file.name)
        .map_err(|_| ApiError::not_found("job file not found"))?;
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|_| ApiError::not_found("job file not found"))?;
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_bytes(file.content_type.as_bytes())
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    let disposition = format!("attachment; filename=\"{}\"", file.name);
    response.headers_mut().insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_bytes(disposition.as_bytes()).map_err(ApiError::internal)?,
    );
    Ok(response)
}

async fn job_events(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<impl IntoResponse> {
    validate_id(&id).map_err(|_| ApiError::not_found("job not found"))?;
    if state.job(&id).await.is_none() {
        return Err(ApiError::not_found("job not found"));
    }
    let receiver = state.subscribe_job(&id).await;
    let current = state
        .job(&id)
        .await
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    let finished = matches!(current.status.as_str(), "done" | "failed");
    let events = stream::unfold(
        (receiver, Some(current), finished),
        |(mut receiver, initial, finished)| async move {
            if let Some(job) = initial {
                let event = job_event(&job);
                return Some((Ok::<Event, Infallible>(event), (receiver, None, finished)));
            }
            if finished {
                return None;
            }
            loop {
                match receiver.recv().await {
                    Ok(job) => {
                        let finished = matches!(job.status.as_str(), "done" | "failed");
                        return Some((
                            Ok::<Event, Infallible>(job_event(&job)),
                            (receiver, None, finished),
                        ));
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    );
    Ok(Sse::new(events).keep_alive(KeepAlive::default()))
}

fn job_event(job: &JobRecord) -> Event {
    let data = serde_json::to_string(job).unwrap_or_else(|_| "{}".to_string());
    Event::default()
        .event("job")
        .id(job.updated_at.to_string())
        .data(data)
}

#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Локальный HTTP-сервер DocForge с встроенным SPA и файловым хранилищем.

mod api;
mod jobs;
mod state;
mod ui;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use axum::routing::get;
use axum::Router;
use tokio::net::TcpListener;

pub use state::AppState;

/// Версия сервера.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Создаёт маршрутизатор для заданного локального хранилища.
pub fn router_with_state(state: AppState) -> Router {
    Router::new()
        .route("/", get(ui::index))
        .route("/health", get(api::health))
        .route("/assets/app.js", get(ui::app_js))
        .route("/assets/styles.css", get(ui::styles_css))
        .nest("/api", api::api_router(state))
        .fallback(ui::fallback)
}

/// Создаёт маршрутизатор с хранилищем по умолчанию.
///
/// Для серверного запуска используйте [`run`] или [`run_with_options`], чтобы
/// получить ошибки инициализации в виде `io::Result`, а не в ответе HTTP.
pub fn router() -> Router {
    match AppState::new(state::default_data_dir(None)) {
        Ok(app_state) => router_with_state(app_state),
        Err(error) => {
            eprintln!("DocForge could not initialize local data storage: {error}");
            Router::new()
                .route("/", get(ui::index))
                .route("/health", get(api::health))
                .route("/assets/app.js", get(ui::app_js))
                .route("/assets/styles.css", get(ui::styles_css))
                .fallback(ui::fallback)
        }
    }
}

/// Запускает сервер на `127.0.0.1` с портом и каталогом данных по умолчанию.
pub async fn run(port: u16) -> io::Result<()> {
    run_with_options(port, None).await
}

/// Запускает сервер на `127.0.0.1` с необязательными параметрами запуска.
pub async fn run_with_options(port: u16, data_dir: Option<PathBuf>) -> io::Result<()> {
    let path = state::default_data_dir(data_dir);
    let app_state = AppState::new(&path)?;
    run_with_state(port, app_state, None, |_| {}).await
}

/// Запускает сервер из готового состояния и вызывает callback после bind.
///
/// `route` задаёт hash-route (например, `editor/<id>`) для стартовой ссылки;
/// callback используется CLI для открытия браузера после успешного bind.
pub async fn run_with_state<F>(
    port: u16,
    app_state: AppState,
    route: Option<&str>,
    on_ready: F,
) -> io::Result<()>
where
    F: FnOnce(&str),
{
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let listener = TcpListener::bind(address).await?;
    let local_address = listener.local_addr()?;
    let route = route
        .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
        .map(|value| format!("&route={value}"))
        .unwrap_or_default();
    let url = format!(
        "http://{local_address}/#token={}{route}",
        app_state.auth_token()
    );
    println!("DocForge listening on http://{local_address}");
    println!("Open this local access link: {url}");
    println!("Data directory: {}", app_state.data_dir().display());
    on_ready(&url);

    axum::serve(listener, router_with_state(app_state))
        .with_graceful_shutdown(shutdown_signal())
        .await
}

/// Imports a local file into an initialized server workspace for `docforge edit`.
pub async fn import_local_file(state: &AppState, path: &Path) -> Result<String, String> {
    api::import_local_file(state, path).await
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::body::{to_bytes, Body};
    use axum::http::{header, Request, StatusCode};
    use serde_json::{json, Value};
    use tokio::sync::Mutex;
    use tokio::time::{sleep, timeout, Duration};
    use tower::ServiceExt;

    static PDFIUM_TEST_LOCK: Mutex<()> = Mutex::const_new(());
    const AUTH_HEADER: &str = "x-docforge-token";

    async fn send(app: &Router, request: Request<Body>) -> axum::response::Response {
        app.clone().oneshot(request).await.expect("HTTP request")
    }

    async fn json_body(response: axum::response::Response) -> Value {
        let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
            .await
            .expect("read HTTP response");
        serde_json::from_slice(&bytes).expect("parse HTTP JSON")
    }

    fn authorized_request(method: &str, uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(AUTH_HEADER, token)
            .body(Body::empty())
            .expect("build authenticated request")
    }

    fn synthetic_pdf() -> Vec<u8> {
        let stream = "BT /F1 18 Tf 72 720 Td (DocForge web acceptance) Tj ET\n";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
            format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::with_capacity(objects.len());
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
        }
        let xref_offset = pdf.len();
        pdf.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Root 1 0 R /Size {} >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        ));
        pdf.into_bytes()
    }

    async fn wait_for_job(app: &Router, token: &str, job_id: &str) -> Value {
        timeout(Duration::from_secs(15), async {
            loop {
                let response = send(
                    app,
                    authorized_request(
                        "GET",
                        &format!("/api/jobs/{job_id}"),
                        token,
                    ),
                )
                .await;
                let body = json_body(response).await;
                let job = body["job"].clone();
                if matches!(job["status"].as_str(), Some("done" | "failed")) {
                    return job;
                }
                sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .expect("background job should reach a terminal state")
    }

    #[tokio::test]
    async fn health_and_embedded_spa_fallback_are_available() {
        let temporary = tempfile::tempdir().expect("temporary data directory");
        let state = AppState::new(temporary.path()).expect("initialize state");
        let app = router_with_state(state);

        let health = send(
            &app,
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .expect("build health request"),
        )
        .await;
        assert_eq!(health.status(), StatusCode::OK);
        let health_json = json_body(health).await;
        assert_eq!(health_json["status"], "ok");

        for path in ["/", "/editor/0123456789abcdef0123456789abcdef"] {
            let response = send(
                &app,
                Request::builder()
                    .uri(path)
                    .body(Body::empty())
                    .expect("build SPA request"),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert!(response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.starts_with("text/html")));
            assert!(response
                .headers()
                .contains_key("content-security-policy"));
        }

        let script = send(
            &app,
            Request::builder()
                .uri("/assets/app.js")
                .body(Body::empty())
                .expect("build script request"),
        )
        .await;
        assert_eq!(script.status(), StatusCode::OK);
        let script_bytes = to_bytes(script.into_body(), 2 * 1024 * 1024)
            .await
            .expect("read embedded script");
        let script_text = String::from_utf8(script_bytes.to_vec()).expect("script is UTF-8");
        assert!(script_text.contains("hashchange"));

        for path in ["/api/missing", "/assets", "/assets/missing.js"] {
            let missing = send(
                &app,
                Request::builder()
                    .uri(path)
                    .body(Body::empty())
                    .expect("build missing route request"),
            )
            .await;
            assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn auth_upload_convert_editor_revisions_and_export_work_over_http() {
        let _pdfium_guard = PDFIUM_TEST_LOCK.lock().await;
        let temporary = tempfile::tempdir().expect("temporary data directory");
        let state = AppState::new(temporary.path()).expect("initialize state");
        let token = state.auth_token().to_string();
        let app = router_with_state(state.clone());

        let unauthorized = send(&app, authorized_request("GET", "/api/system", "wrong-token")).await;
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let session = send(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/session")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "token": token.clone() }).to_string()))
                .expect("build session request"),
        )
        .await;
        assert_eq!(session.status(), StatusCode::NO_CONTENT);
        let cookie = session
            .headers()
            .get(header::SET_COOKIE)
            .expect("session cookie")
            .to_str()
            .expect("cookie header is UTF-8")
            .to_string();
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Strict"));
        let cookie_value = cookie.split(';').next().expect("cookie key-value");
        let cookie_authorized = send(
            &app,
            Request::builder()
                .uri("/api/system")
                .header(header::COOKIE, cookie_value)
                .body(Body::empty())
                .expect("build cookie-authenticated request"),
        )
        .await;
        assert_eq!(cookie_authorized.status(), StatusCode::OK);
        let same_origin_write = send(
            &app,
            Request::builder()
                .method("PATCH")
                .uri("/api/settings")
                .header(header::HOST, "127.0.0.1:8765")
                .header(header::COOKIE, cookie_value)
                .header(header::ORIGIN, "http://127.0.0.1:8765")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "defaultLanguage": "en" }).to_string()))
                .expect("build same-origin request"),
        )
        .await;
        assert_eq!(same_origin_write.status(), StatusCode::OK);
        let cross_origin_write = send(
            &app,
            Request::builder()
                .method("PATCH")
                .uri("/api/settings")
                .header(header::HOST, "127.0.0.1:8765")
                .header(header::COOKIE, cookie_value)
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "defaultLanguage": "en" }).to_string()))
                .expect("build cross-origin request"),
        )
        .await;
        assert_eq!(cross_origin_write.status(), StatusCode::UNAUTHORIZED);

        let boundary = "docforge-acceptance-boundary";
        let mut multipart = Vec::new();
        multipart.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"../../acceptance.pdf\"\r\nContent-Type: application/pdf\r\n\r\n"
            )
            .as_bytes(),
        );
        multipart.extend_from_slice(&synthetic_pdf());
        multipart.extend_from_slice(
            format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nen\r\n--{boundary}--\r\n").as_bytes(),
        );
        let upload = send(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/uploads")
                .header(AUTH_HEADER, token.as_str())
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(multipart))
                .expect("build upload request"),
        )
        .await;
        assert_eq!(upload.status(), StatusCode::CREATED);
        let upload_json = json_body(upload).await;
        let document_id = upload_json["document"]["id"]
            .as_str()
            .expect("document ID")
            .to_string();
        let upload_id = upload_json["upload"]["id"]
            .as_str()
            .expect("upload ID")
            .to_string();
        assert_eq!(upload_json["upload"]["name"], "acceptance.pdf");
        let block = upload_json["document"]["blockCount"]
            .as_u64()
            .expect("block count");
        assert!(block > 0, "synthetic PDF text should be extracted");

        let create_conversion = send(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/jobs")
                .header(AUTH_HEADER, token.as_str())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "kind": "convert", "documentId": document_id.clone(), "target": "docx" })
                        .to_string(),
                ))
                .expect("build conversion request"),
        )
        .await;
        assert_eq!(create_conversion.status(), StatusCode::ACCEPTED);
        let conversion_json = json_body(create_conversion).await;
        let conversion_id = conversion_json["job"]["id"]
            .as_str()
            .expect("conversion job ID")
            .to_string();
        assert_eq!(conversion_json["job"]["status"], "queued");
        let conversion = wait_for_job(&app, &token, &conversion_id).await;
        assert_eq!(conversion["status"], "done");
        assert!(conversion["files"][0]["name"]
            .as_str()
            .is_some_and(|name| name.ends_with(".docx")));
        let events = send(
            &app,
            authorized_request(
                "GET",
                &format!("/api/jobs/{conversion_id}/events"),
                &token,
            ),
        )
        .await;
        assert_eq!(events.status(), StatusCode::OK);
        let event_bytes = to_bytes(events.into_body(), 64 * 1024)
            .await
            .expect("read terminal SSE event");
        let event_text = String::from_utf8(event_bytes.to_vec()).expect("SSE event is UTF-8");
        assert!(event_text.contains("event: job"));
        assert!(event_text.contains("\"status\":\"done\""));

        let converted_file = send(
            &app,
            authorized_request(
                "GET",
                &format!("/api/jobs/{conversion_id}/download?format=docx"),
                &token,
            ),
        )
        .await;
        assert_eq!(converted_file.status(), StatusCode::OK);
        let converted_bytes = to_bytes(converted_file.into_body(), 8 * 1024 * 1024)
            .await
            .expect("read converted DOCX");
        assert!(converted_bytes.starts_with(b"PK\x03\x04"));

        let document_response = send(
            &app,
            authorized_request(
                "GET",
                &format!("/api/documents/{document_id}"),
                &token,
            ),
        )
        .await;
        let document_json = json_body(document_response).await;
        let block_id = document_json["document"]["spec"]["pages"][0]["blocks"][0]["id"]
            .as_str()
            .expect("paragraph block ID")
            .to_string();
        let patch = send(
            &app,
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/documents/{document_id}"))
                .header(AUTH_HEADER, token.as_str())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "edits": [{ "blockId": block_id, "text": "Revised by the DocForge editor." }],
                        "note": "e2e edit"
                    })
                    .to_string(),
                ))
                .expect("build editor PATCH"),
        )
        .await;
        assert_eq!(patch.status(), StatusCode::OK);
        let patched = json_body(patch).await;
        assert_eq!(patched["applied"], 1);
        assert!(patched["revisionId"].as_str().is_some());

        let revisions = send(
            &app,
            authorized_request(
                "GET",
                &format!("/api/documents/{document_id}/revisions"),
                &token,
            ),
        )
        .await;
        let revisions_json = json_body(revisions).await;
        assert_eq!(revisions_json["count"], 1);
        assert_eq!(revisions_json["revisions"][0]["note"], "e2e edit");

        let compare = send(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/jobs")
                .header(AUTH_HEADER, token.as_str())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "kind": "compare",
                        "aId": document_id.clone(),
                        "bId": document_id.clone(),
                        "pages": true
                    })
                    .to_string(),
                ))
                .expect("build comparison request"),
        )
        .await;
        assert_eq!(compare.status(), StatusCode::ACCEPTED);
        let compare_json = json_body(compare).await;
        let compare_id = compare_json["job"]["id"]
            .as_str()
            .expect("comparison job ID")
            .to_string();
        let comparison = wait_for_job(&app, &token, &compare_id).await;
        assert_eq!(comparison["status"], "done");
        assert_eq!(
            comparison["output"]["diff"]["summary"]["similarity_percent"].as_f64(),
            Some(100.0)
        );
        assert_eq!(
            comparison["files"].as_array().map(|files| files.len()),
            Some(2)
        );
        assert_eq!(comparison["output"]["pages"][0]["page"], 1);
        assert_eq!(comparison["output"]["pages"][0]["similarity"], 100.0);

        let export = send(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/api/documents/{document_id}/export"))
                .header(AUTH_HEADER, token.as_str())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "format": "docx" }).to_string()))
                .expect("build DOCX export request"),
        )
        .await;
        assert_eq!(export.status(), StatusCode::ACCEPTED);
        let export_json = json_body(export).await;
        let export_id = export_json["job"]["id"]
            .as_str()
            .expect("export job ID")
            .to_string();
        let exported = wait_for_job(&app, &token, &export_id).await;
        assert_eq!(exported["status"], "done");
        let downloaded_export = send(
            &app,
            authorized_request(
                "GET",
                &format!("/api/jobs/{export_id}/download?format=docx"),
                &token,
            ),
        )
        .await;
        assert_eq!(downloaded_export.status(), StatusCode::OK);
        let docx_bytes = to_bytes(downloaded_export.into_body(), 8 * 1024 * 1024)
            .await
            .expect("read editor DOCX export");
        assert!(docx_bytes.starts_with(b"PK\x03\x04"));

        let deleted_upload = send(
            &app,
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/uploads/{upload_id}"))
                .header(AUTH_HEADER, token.as_str())
                .body(Body::empty())
                .expect("build upload deletion request"),
        )
        .await;
        assert_eq!(deleted_upload.status(), StatusCode::NO_CONTENT);

        let persisted = AppState::new(temporary.path()).expect("reload persistent state");
        assert!(persisted.auth_token() == token);
        assert!(persisted.data_dir().starts_with(temporary.path()));
        assert_eq!(persisted.jobs().await.len(), 3);
        assert_eq!(persisted.revisions(&document_id).await.len(), 1);
        assert!(persisted.uploads().await.is_empty());
        let persisted_document = persisted
            .document(&document_id)
            .await
            .expect("saved document remains after source deletion");
        assert!(persisted_document.source_upload_id.is_none());
        assert_eq!(
            persisted_document.spec.pages[0].blocks[0].text,
            "Revised by the DocForge editor."
        );
    }

    #[tokio::test]
    async fn settings_and_storage_path_checks_are_persistent_and_safe() {
        let temporary = tempfile::tempdir().expect("temporary data directory");
        let state = AppState::new(temporary.path()).expect("initialize state");
        let token = state.auth_token().to_string();
        let app = router_with_state(state);
        let response = send(
            &app,
            Request::builder()
                .method("PATCH")
                .uri("/api/settings")
                .header(AUTH_HEADER, token)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "defaultLanguage": "en" }).to_string()))
                .expect("build settings request"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let reloaded = AppState::new(temporary.path()).expect("reload state");
        assert_eq!(reloaded.settings().await.default_language, "en");
        assert!(state::validate_id("../../outside").is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn storage_rejects_symlinked_data_subdirectories() {
        use std::os::unix::fs::symlink;

        let temporary = tempfile::tempdir().expect("temporary data directory");
        let state = AppState::new(temporary.path()).expect("initialize state");
        let uploads = temporary.path().join("uploads");
        let outside = temporary.path().join("outside");
        std::fs::create_dir(&outside).expect("create outside directory");
        std::fs::remove_dir(&uploads).expect("remove uploads directory");
        symlink(&outside, &uploads).expect("link uploads outside data directory");

        assert!(state
            .inner
            .store
            .upload_dir("0123456789abcdef0123456789abcdef")
            .is_err());
    }

    #[tokio::test]
    async fn queued_jobs_can_be_cancelled_without_running_external_tools() {
        let temporary = tempfile::tempdir().expect("temporary data directory");
        let state = AppState::new(temporary.path()).expect("initialize state");
        let token = state.auth_token().to_string();
        let now = state::now_ms();
        let job_id = "0123456789abcdef0123456789abcdef".to_string();
        state
            .create_job(state::JobRecord {
                id: job_id.clone(),
                kind: "convert".to_string(),
                status: "queued".to_string(),
                stage: "queued".to_string(),
                progress: 0,
                done: Some(0),
                total: None,
                created_at: now,
                updated_at: now,
                input: json!({}),
                output: None,
                files: Vec::new(),
                error: None,
            })
            .await
            .expect("persist queued job");
        let app = router_with_state(state);
        let cancelled = send(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/api/jobs/{job_id}/cancel"))
                .header(AUTH_HEADER, token.as_str())
                .body(Body::empty())
                .expect("build cancellation request"),
        )
        .await;
        assert_eq!(cancelled.status(), StatusCode::OK);
        let cancelled_json = json_body(cancelled).await;
        assert_eq!(cancelled_json["job"]["stage"], "cancelling");
        assert!(state::AppState::new(temporary.path()).is_ok());
    }
}

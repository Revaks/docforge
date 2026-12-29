#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Локальный HTTP-сервер DocForge с встроенным SPA и файловым хранилищем.

mod api;
mod jobs;
mod state;
mod ui;

use std::io::{self, Write};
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
        .route("/assets/i18n.js", get(ui::i18n_js))
        .route("/assets/app.js", get(ui::app_js))
        .route("/assets/styles.css", get(ui::styles_css))
        .nest("/api", api::api_router(state))
        .fallback(ui::fallback)
}

/// Возвращает каталог локальных данных, который использует приложение.
///
/// Явный путь имеет приоритет, затем `DOCFORGE_DATA_DIR`, затем
/// пользовательский каталог данных ОС (`%LOCALAPPDATA%\DocForge` в Windows,
/// `$XDG_DATA_HOME/DocForge` или `~/.local/share/DocForge` в Unix). Если
/// подходящий каталог определить не удалось, используется `./docforge-data`.
pub fn data_directory(explicit: Option<PathBuf>) -> PathBuf {
    state::default_data_dir(explicit)
}

/// Создаёт маршрутизатор с хранилищем по умолчанию.
///
/// Для серверного запуска используйте [`run`] или [`run_with_options`], чтобы
/// получить ошибки инициализации в виде `io::Result`, а не в ответе HTTP.
pub fn router() -> Router {
    match AppState::new(data_directory(None)) {
        Ok(app_state) => router_with_state(app_state),
        Err(error) => {
            let _ = writeln!(
                io::stderr(),
                "DocForge could not initialize local data storage: {error}"
            );
            Router::new()
                .route("/", get(ui::index))
                .route("/health", get(api::health))
                .route("/assets/i18n.js", get(ui::i18n_js))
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
    let path = data_directory(data_dir);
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
    // A desktop build has no console. Writing to an inaccessible stdout must
    // not panic the server task, so diagnostics are best-effort here.
    let mut output = io::stdout();
    let _ = writeln!(output, "DocForge listening on http://{local_address}");
    let _ = writeln!(output, "Open this local access link: {url}");
    let _ = writeln!(output, "Data directory: {}", app_state.data_dir().display());
    let _ = output.flush();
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

    use std::io::Cursor;
    use std::process::Command;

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

    async fn upload_pdf(app: &Router, token: &str, filename: &str, bytes: &[u8]) -> Value {
        upload_file(app, token, filename, "application/pdf", bytes, "en").await
    }

    async fn upload_file(
        app: &Router,
        token: &str,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
        language: &str,
    ) -> Value {
        let boundary = "docforge-http-upload-boundary";
        let mut multipart = Vec::new();
        multipart.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )
            .as_bytes(),
        );
        multipart.extend_from_slice(bytes);
        multipart.extend_from_slice(
            format!(
                "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n{language}\r\n--{boundary}--\r\n"
            )
            .as_bytes(),
        );
        let response = send(
            app,
            Request::builder()
                .method("POST")
                .uri("/api/uploads")
                .header(AUTH_HEADER, token)
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(multipart))
                .expect("build upload request"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        json_body(response).await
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

    fn synthetic_ocr_pdf() -> Vec<u8> {
        // A 10° counterclockwise tilt around the PDF page center. The
        // rasterized document mixes a ruled grid with a borderless grid.
        let stream = "q 0.984808 0.173648 -0.173648 0.984808 73.416 -47.123 cm\n\
            BT /F1 34 Tf 1 0 0 1 80 690 Tm (DOCFORGE OCR TEST 123) Tj ET\n\
            1.5 w 50 420 m 560 420 l 560 620 l 50 620 l h S\n\
            50 550 m 560 550 l S 50 485 m 560 485 l S 300 420 m 300 550 l S\n\
            BT /F1 28 Tf 1 0 0 1 70 575 Tm (MERGED HEADER) Tj ET\n\
            BT /F1 28 Tf 1 0 0 1 70 510 Tm (ITEM) Tj ET\n\
            BT /F1 28 Tf 1 0 0 1 350 510 Tm (PRICE) Tj ET\n\
            BT /F1 28 Tf 1 0 0 1 70 445 Tm (PAPER) Tj ET\n\
            BT /F1 28 Tf 1 0 0 1 350 445 Tm (125) Tj ET\n\
            BT /F1 25 Tf 1 0 0 1 65 330 Tm (NAME) Tj 1 0 0 1 285 330 Tm (QTY) Tj 1 0 0 1 445 330 Tm (COST) Tj ET\n\
            BT /F1 25 Tf 1 0 0 1 65 280 Tm (INK) Tj 1 0 0 1 285 280 Tm (12) Tj 1 0 0 1 445 280 Tm (55.25) Tj ET\n\
            BT /F1 25 Tf 1 0 0 1 65 230 Tm (PAPER) Tj 1 0 0 1 445 230 Tm (95.50) Tj ET\n\
            BT /F1 25 Tf 1 0 0 1 65 180 Tm (FOLDER) Tj 1 0 0 1 285 180 Tm (3) Tj 1 0 0 1 445 180 Tm (12.20) Tj ET\nQ\n";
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
        timeout(Duration::from_secs(60), async {
            loop {
                let response = send(
                    app,
                    authorized_request("GET", &format!("/api/jobs/{job_id}"), token),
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
            assert!(response.headers().contains_key("content-security-policy"));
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
        assert!(script_text.contains("document.title || document.name"));
        assert!(script_text.contains("function syncVisiblePage(changed)"));
        assert!(script_text.contains("function syncSettingsPage(changed)"));
        assert!(script_text.contains("language.dataset.dirty !== \"true\""));
        assert!(!script_text.contains("state.page !== \"editor\") render();"));
        assert!(script_text.contains("ac-workspace"));
        assert!(script_text.contains("switchLanguage"));

        let i18n_script = send(
            &app,
            Request::builder()
                .uri("/assets/i18n.js")
                .body(Body::empty())
                .expect("build i18n request"),
        )
        .await;
        assert_eq!(i18n_script.status(), StatusCode::OK);
        let i18n_bytes = to_bytes(i18n_script.into_body(), 2 * 1024 * 1024)
            .await
            .expect("read embedded i18n script");
        let i18n_text = String::from_utf8(i18n_bytes.to_vec()).expect("i18n is UTF-8");
        assert!(i18n_text.contains("DocForgeI18n"));
        assert!(i18n_text.contains("Локальная студия документов"));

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

        let unauthorized = send(
            &app,
            authorized_request("GET", "/api/system", "wrong-token"),
        )
        .await;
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

        let upload_bytes = synthetic_pdf();
        let upload_json = upload_pdf(&app, &token, "../../acceptance.pdf", &upload_bytes).await;
        let document_id = upload_json["document"]["id"]
            .as_str()
            .expect("document ID")
            .to_string();
        let upload_id = upload_json["upload"]["id"]
            .as_str()
            .expect("upload ID")
            .to_string();
        assert_eq!(upload_json["upload"]["name"], "acceptance.pdf");
        assert_eq!(upload_json["document"]["title"], "acceptance");
        let other_upload = upload_pdf(&app, &token, "other-version.pdf", &upload_bytes).await;
        assert_eq!(other_upload["document"]["title"], "other-version");
        let other_document_id = other_upload["document"]["id"]
            .as_str()
            .expect("second document ID")
            .to_string();
        let other_upload_id = other_upload["upload"]["id"]
            .as_str()
            .expect("second upload ID")
            .to_string();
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
        assert_eq!(conversion["files"][0]["name"], "acceptance.docx");
        let events = send(
            &app,
            authorized_request("GET", &format!("/api/jobs/{conversion_id}/events"), &token),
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
            authorized_request("GET", &format!("/api/documents/{document_id}"), &token),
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
                        "bId": other_document_id,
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
            Some(0.0)
        );
        assert_eq!(
            comparison["files"].as_array().map(|files| files.len()),
            Some(2)
        );
        assert_eq!(
            comparison["files"][0]["name"],
            "acceptance-vs-other-version.json"
        );
        assert_eq!(
            comparison["files"][1]["name"],
            "acceptance-vs-other-version.html"
        );
        for (filename, content_type) in [
            ("acceptance-vs-other-version.json", "application/json"),
            ("acceptance-vs-other-version.html", "text/html"),
        ] {
            let report = send(
                &app,
                authorized_request(
                    "GET",
                    &format!("/api/jobs/{compare_id}/download?file={filename}"),
                    &token,
                ),
            )
            .await;
            assert_eq!(report.status(), StatusCode::OK);
            assert!(report
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.starts_with(content_type)));
            let report_bytes = to_bytes(report.into_body(), 2 * 1024 * 1024)
                .await
                .expect("read comparison report download");
            assert!(!report_bytes.is_empty());
        }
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
        assert_eq!(exported["files"][0]["name"], "acceptance.docx");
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
        let deleted_other_upload = send(
            &app,
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/uploads/{other_upload_id}"))
                .header(AUTH_HEADER, token.as_str())
                .body(Body::empty())
                .expect("build second upload deletion request"),
        )
        .await;
        assert_eq!(deleted_other_upload.status(), StatusCode::NO_CONTENT);

        let persisted = AppState::new(temporary.path()).expect("reload persistent state");
        assert!(persisted.auth_token() == token);
        let expected_data_dir =
            std::fs::canonicalize(temporary.path()).expect("canonicalize temporary data directory");
        assert_eq!(persisted.data_dir(), expected_data_dir.as_path());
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
    async fn digitize_job_downloads_searchable_pdf_and_docx_over_http_when_ocr_is_available() {
        let _pdfium_guard = PDFIUM_TEST_LOCK.lock().await;
        let required = std::env::var("DOCFORGE_REQUIRE_TESSERACT").is_ok_and(|value| value == "1");
        let tesseract_available = docforge_core::TesseractCli::new().is_available();
        let english_data_installed = Command::new("tesseract")
            .args(["--list-langs"])
            .output()
            .is_ok_and(|output| {
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .any(|line| line.trim() == "eng")
            });
        let searchable_pdf_font_available = docforge_core::find_cyrillic_font().is_some();
        if !tesseract_available || !english_data_installed || !searchable_pdf_font_available {
            if required {
                panic!(
                    "Tesseract with eng trained data and a searchable-PDF font is required for this CI test"
                );
            }
            eprintln!(
                "Skipping HTTP OCR e2e: required Tesseract, eng data, or PDF font is missing"
            );
            return;
        }

        let temporary = tempfile::tempdir().expect("temporary data directory");
        let state = AppState::new(temporary.path()).expect("initialize state");
        let token = state.auth_token().to_string();
        let app = router_with_state(state);
        let scan = synthetic_ocr_pdf();
        let upload = upload_pdf(&app, &token, "OCR Acceptance Scan.pdf", &scan).await;
        assert_eq!(upload["document"]["title"], "OCR Acceptance Scan");
        let upload_id = upload["upload"]["id"]
            .as_str()
            .expect("uploaded scan ID")
            .to_string();

        let created = send(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/jobs")
                .header(AUTH_HEADER, token.as_str())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "kind": "digitize",
                        "uploadId": upload_id,
                        "language": "eng",
                        "dpi": 200
                    })
                    .to_string(),
                ))
                .expect("build digitization request"),
        )
        .await;
        assert_eq!(created.status(), StatusCode::ACCEPTED);
        let created_json = json_body(created).await;
        let job_id = created_json["job"]["id"]
            .as_str()
            .expect("digitization job ID")
            .to_string();
        let job = wait_for_job(&app, &token, &job_id).await;
        assert_eq!(job["status"], "done", "digitization job failed: {job}");
        assert_eq!(
            job["files"][0]["name"],
            "ocr-acceptance-scan-searchable.pdf"
        );
        assert_eq!(job["files"][1]["name"], "ocr-acceptance-scan.docx");

        let searchable_pdf = send(
            &app,
            authorized_request(
                "GET",
                &format!("/api/jobs/{job_id}/download?format=pdf"),
                &token,
            ),
        )
        .await;
        assert_eq!(searchable_pdf.status(), StatusCode::OK);
        assert!(searchable_pdf
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("application/pdf")));
        let searchable_pdf_bytes = to_bytes(searchable_pdf.into_body(), 16 * 1024 * 1024)
            .await
            .expect("read searchable PDF download");
        assert!(searchable_pdf_bytes.starts_with(b"%PDF"));
        let searchable_pdf_path = temporary.path().join("downloaded-searchable.pdf");
        std::fs::write(&searchable_pdf_path, &searchable_pdf_bytes)
            .expect("write downloaded searchable PDF");
        let searchable_text = docforge_core::page_texts(&searchable_pdf_path)
            .expect("read searchable PDF text layer")
            .into_iter()
            .map(|page| page.text)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            searchable_text.to_ascii_uppercase().contains("OCR"),
            "searchable PDF has no extractable OCR text: {searchable_text:?}"
        );

        let docx = send(
            &app,
            authorized_request(
                "GET",
                &format!("/api/jobs/{job_id}/download?format=docx"),
                &token,
            ),
        )
        .await;
        assert_eq!(docx.status(), StatusCode::OK);
        let docx_mime = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
        assert!(docx
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with(docx_mime)));
        let docx_bytes = to_bytes(docx.into_body(), 16 * 1024 * 1024)
            .await
            .expect("read digitized DOCX download");
        assert!(docx_bytes.starts_with(b"PK\x03\x04"));
        let docx_path = temporary.path().join("downloaded-ocr.docx");
        std::fs::write(&docx_path, &docx_bytes).expect("write downloaded OCR DOCX");
        let docx_spec = docforge_core::read_docx(&docx_path, "eng").expect("parse digitized DOCX");
        let docx_text = docx_spec
            .pages
            .iter()
            .flat_map(|page| page.blocks.iter())
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            docx_text.to_ascii_uppercase().contains("OCR"),
            "digitized DOCX has no OCR text: {docx_text:?}"
        );

        let digitized_document_id = job["output"]["documentId"]
            .as_str()
            .expect("digitized document ID");
        let digitized_document = send(
            &app,
            authorized_request(
                "GET",
                &format!("/api/documents/{digitized_document_id}"),
                &token,
            ),
        )
        .await;
        let digitized_document = json_body(digitized_document).await;
        assert_eq!(
            digitized_document["document"]["title"],
            "OCR Acceptance Scan"
        );
        let page = &digitized_document["document"]["spec"]["pages"][0];
        let angle = page["deskew_angle_deg"]
            .as_f64()
            .expect("deskew angle saved in document");
        assert!((angle - 10.0).abs() < 0.7, "unexpected correction {angle}");
        let original_path = digitized_document["document"]["spec"]["meta"]["source_path"]
            .as_str()
            .unwrap();
        assert_eq!(
            std::fs::read(original_path).unwrap(),
            scan,
            "source file must remain intact"
        );
        let blocks = page["blocks"].as_array().unwrap();
        let mut words = blocks
            .iter()
            .filter_map(|block| block["ocr_words"].as_array())
            .flatten();
        let word = words
            .find(|word| {
                word["text"]
                    .as_str()
                    .is_some_and(|text| text.to_ascii_uppercase().contains("OCR"))
            })
            .expect("original OCR word evidence");
        assert!((0.0..=100.0).contains(&word["confidence"].as_f64().unwrap()));
        assert!(word["bbox"]["x0"].is_number());
        let tables = blocks
            .iter()
            .filter_map(|block| block.get("table"))
            .collect::<Vec<_>>();
        assert_eq!(
            tables.len(),
            2,
            "expected one ruled and one borderless table: {blocks:?}"
        );
        let table = tables
            .iter()
            .find(|table| table["borderless"] == false)
            .expect("ruled table recovered from OCR raster");
        let cells = table["cells"].as_array().unwrap();
        assert_eq!(cells.len(), 5);
        assert_eq!(cells[0]["column_span"], 2);
        assert!(!cells[0]["ocr_words"].as_array().unwrap().is_empty());
        assert!(cells[0]["text"]
            .as_str()
            .unwrap()
            .to_uppercase()
            .contains("MERGED HEADER"));
        assert!(cells
            .iter()
            .any(|cell| cell["text"].as_str().unwrap().contains("125")));
        assert!(String::from_utf8_lossy(&docx_bytes).contains("w:gridSpan"));
        let borderless = tables
            .iter()
            .find(|table| table["borderless"] == true)
            .expect("borderless grid recovered");
        assert_eq!(borderless["columns"].as_array().unwrap().len(), 4);
        assert_eq!(borderless["rows"].as_array().unwrap().len(), 5);
        let cells = borderless["cells"].as_array().unwrap();
        assert_eq!(cells[0]["text"], "NAME");
        assert_eq!(cells[7]["text"], "");
        assert!(cells[8]["text"].as_str().unwrap().contains("95"));
        assert!(cells[8]["content_bbox"]["x0"].is_number());
        assert!(String::from_utf8_lossy(&docx_bytes).contains("w:top w:val=\"nil\""));
        let spec: docforge_core::DocumentSpec =
            serde_json::from_value(digitized_document["document"]["spec"].clone()).unwrap();
        let epub = docforge_core::write_epub(&spec).unwrap();
        assert!(String::from_utf8_lossy(&epub).contains("<table class=\"borderless\">"));

        let corrected = send(&app, Request::builder().method("POST").uri(format!("/api/documents/{digitized_document_id}/ocr")).header(AUTH_HEADER, token.as_str()).header(header::CONTENT_TYPE, "application/json").body(Body::from(json!({
            "baseUpdatedAt": digitized_document["document"]["updatedAt"], "page": 0, "language": "eng", "corners": [{"x":0,"y":0},{"x":1,"y":0},{"x":1,"y":1},{"x":0,"y":1}]
        }).to_string())).unwrap()).await;
        assert_eq!(corrected.status(), StatusCode::OK);
        let corrected = json_body(corrected).await;
        let corrected_page = &corrected["document"]["spec"]["pages"][0];
        assert_eq!(corrected_page["perspective_corrected"], true);
        assert_ne!(corrected_page["image"]["path"], page["image"]["path"]);
        assert!(corrected_page["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| !block["text"].as_str().unwrap_or_default().is_empty()));
        assert_eq!(std::fs::read(original_path).unwrap(), scan);
    }

    #[tokio::test]
    async fn editor_cell_and_signature_updates_persist_and_export() {
        let _pdfium_guard = PDFIUM_TEST_LOCK.lock().await;
        let temporary = tempfile::tempdir().unwrap();
        let state = AppState::new(temporary.path()).unwrap();
        let token = state.auth_token().to_string();
        let app = router_with_state(state.clone());
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(600, 800, image::Rgb([255; 3])))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let upload = upload_file(
            &app,
            &token,
            "form.png",
            "image/png",
            &png.into_inner(),
            "en",
        )
        .await;
        let id = upload["document"]["id"].as_str().unwrap();
        let mut document = state.document(id).await.unwrap();
        let table = docforge_core::Table {
            borderless: false,
            columns: vec![0.1, 0.5, 0.9],
            rows: vec![0.1, 0.2, 0.3],
            cells: vec![
                docforge_core::TableCell {
                    row: 0,
                    column: 0,
                    row_span: 1,
                    column_span: 2,
                    text: "Header".into(),
                    content_bbox: None,
                    ocr_words: vec![],
                },
                docforge_core::TableCell {
                    row: 1,
                    column: 0,
                    row_span: 1,
                    column_span: 1,
                    text: "Old".into(),
                    content_bbox: None,
                    ocr_words: vec![],
                },
                docforge_core::TableCell {
                    row: 1,
                    column: 1,
                    row_span: 1,
                    column_span: 1,
                    text: String::new(),
                    content_bbox: None,
                    ocr_words: vec![],
                },
            ],
        };
        let mut block = docforge_core::Block::new(
            0,
            0,
            docforge_core::BlockKind::Table,
            table.text(),
            docforge_core::BBox::new(0.1, 0.1, 0.9, 0.3),
        );
        block.table = Some(table);
        document.spec.pages[0].blocks.push(block);
        state.save_document(document).await.unwrap();
        let uri = format!("/api/documents/{id}");
        let patch = |body: Value| {
            Request::builder()
                .method("PATCH")
                .uri(&uri)
                .header(AUTH_HEADER, &token)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let signature = json!({"strokes":[[{"x":0.6,"y":0.7},{"x":0.8,"y":0.7}]]});
        let invalid = send(
            &app,
            patch(json!({"signatures":[{"page":0,"signature":{"strokes":[[{"x":5,"y":0.7}]]}}]})),
        )
        .await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        let response = send(&app,patch(json!({"edits":[{"blockId":"p0-b000","cells":["Header","Updated\nvalue","Empty filled"]}], "signatures":[{"page":0,"signature":signature}]}))).await;
        assert_eq!(response.status(), StatusCode::OK);
        let response = json_body(response).await;
        assert_eq!(response["applied"], 2);
        assert_eq!(
            response["document"]["spec"]["pages"][0]["blocks"][0]["table"]["cells"][1]["text"],
            "Updated\nvalue"
        );
        let revision = state.revisions(id).await;
        assert_eq!(revision.len(), 1);
        assert!(revision[0].snapshot.spec.pages[0].signature.is_none());
        let reopened = AppState::new(temporary.path()).unwrap();
        let saved = reopened.document(id).await.unwrap();
        assert!(saved.spec.pages[0].signature.as_ref().unwrap().is_valid());
        assert!(saved.spec.pages[0].blocks[0].text.contains("Updated value"));
        let source = send(
            &app,
            authorized_request("GET", &format!("{uri}/pages/0/image"), &token),
        )
        .await;
        assert_eq!(source.status(), StatusCode::OK);
        for (format, extension) in [("docx", "docx"), ("epub", "epub"), ("pdf_scan", "pdf")] {
            if format == "pdf_scan" && docforge_core::find_cyrillic_font().is_none() {
                continue;
            }
            let response = send(
                &app,
                Request::builder()
                    .method("POST")
                    .uri(format!("{uri}/export"))
                    .header(AUTH_HEADER, &token)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json!({"format":format}).to_string()))
                    .unwrap(),
            )
            .await;
            assert_eq!(response.status(), StatusCode::ACCEPTED);
            let job = json_body(response).await;
            let job_id = job["job"]["id"].as_str().unwrap();
            assert_eq!(wait_for_job(&app, &token, job_id).await["status"], "done");
            let response = send(
                &app,
                authorized_request(
                    "GET",
                    &format!("/api/jobs/{job_id}/download?format={extension}"),
                    &token,
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
                .await
                .unwrap();
            if format == "pdf_scan" {
                let path = temporary.path().join("signed.pdf");
                std::fs::write(&path, &bytes).unwrap();
                let image = docforge_core::render_page(&path, 0, 600).unwrap().to_rgb8();
                assert!(
                    image.get_pixel(420, 560)[0] < 100,
                    "signature should be visible at its page coordinates"
                );
            } else {
                let archive = String::from_utf8_lossy(&bytes);
                assert!(archive.contains("Updated"));
                assert!(archive.contains(if format == "docx" {
                    "word/media/ink1.png"
                } else {
                    "chapter-001-ink.png"
                }));
                assert!(archive.contains(if format == "docx" {
                    "w:gridSpan"
                } else {
                    "colspan=\"2\""
                }));
            }
        }
        let response = send(
            &app,
            patch(json!({"signatures":[{"page":0,"signature":null}]})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(state.document(id).await.unwrap().spec.pages[0]
            .signature
            .is_none());
    }

    #[tokio::test]
    async fn docx_and_raster_upload_titles_use_original_file_stems() {
        let temporary = tempfile::tempdir().expect("temporary data directory");
        let state = AppState::new(temporary.path()).expect("initialize state");
        let token = state.auth_token().to_string();
        let app = router_with_state(state);

        let mut source = docforge_core::DocumentSpec::new("Embedded title", "en");
        let mut page = docforge_core::PageSpec::new(0, 612.0, 792.0);
        page.blocks.push(docforge_core::Block::new(
            0,
            0,
            docforge_core::BlockKind::Title,
            "Embedded title",
            docforge_core::BBox::new(0.1, 0.1, 0.9, 0.2),
        ));
        source.pages.push(page);
        let docx_bytes = docforge_core::write_docx(&source).expect("write DOCX upload fixture");
        let docx = upload_file(
            &app,
            &token,
            "Quarterly Review.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            &docx_bytes,
            "en",
        )
        .await;
        assert_eq!(docx["document"]["title"], "Quarterly Review");

        let mut image_bytes = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            16,
            16,
            image::Rgb([255, 255, 255]),
        ))
        .write_to(&mut image_bytes, image::ImageFormat::Png)
        .expect("encode PNG upload fixture");
        let image_bytes = image_bytes.into_inner();
        let raster = upload_file(
            &app,
            &token,
            "Scanned Receipt.png",
            "image/png",
            &image_bytes,
            "en",
        )
        .await;
        assert_eq!(raster["document"]["title"], "Scanned Receipt");
    }

    #[tokio::test]
    async fn local_file_import_preserves_filename_title_for_edit_server() {
        let _pdfium_guard = PDFIUM_TEST_LOCK.lock().await;
        let temporary = tempfile::tempdir().expect("temporary edit workspace");
        let source = temporary.path().join("Research Notes.pdf");
        std::fs::write(&source, synthetic_pdf()).expect("write local PDF fixture");
        let state =
            AppState::new(temporary.path().join("data")).expect("initialize edit workspace");
        let token = state.auth_token().to_string();
        let document_id = import_local_file(&state, &source)
            .await
            .expect("import local file for the editor");
        let imported = state
            .document(&document_id)
            .await
            .expect("imported document is stored");
        assert_eq!(imported.name, "Research Notes.pdf");
        assert_eq!(imported.title, "Research Notes");

        let app = router_with_state(state);
        let response = send(
            &app,
            authorized_request("GET", &format!("/api/documents/{document_id}"), &token),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let response_json = json_body(response).await;
        assert_eq!(response_json["document"]["title"], "Research Notes");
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

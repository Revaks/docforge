#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Локальный HTTP-сервер DocForge.
//!
//! Этап 1: минимальный сервер и проверка работоспособности.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};

use axum::{response::Html, routing::get, Json, Router};
use serde::Serialize;
use tokio::net::TcpListener;

/// Версия сервера.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    application: &'static str,
    version: &'static str,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        application: "DocForge",
        version: VERSION,
    })
}

async fn index() -> Html<&'static str> {
    Html(
        r#"<!DOCTYPE html>
<html lang="ru">
<head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>DocForge</title>
</head>
<body>
    <main>
        <h1>DocForge</h1>
        <p>Локальный сервер запущен.</p>
        <p>Веб-интерфейс находится в разработке.</p>
    </main>
</body>
</html>"#,
    )
}

/// Создаёт маршрутизатор HTTP-сервера.
pub fn router() -> Router {
    Router::new()
        .route("/", get(index))
        .route("/health", get(health))
}

/// Запускает сервер исключительно на локальном интерфейсе.
pub async fn run(port: u16) -> io::Result<()> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));

    let listener = TcpListener::bind(address).await?;

    println!("DocForge запущен: http://{}", listener.local_addr()?);

    axum::serve(listener, router())
        .with_graceful_shutdown(shutdown_signal())
        .await
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn health_returns_ok() {
        let response = router()
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("health request");

        assert_eq!(response.status(), StatusCode::OK);

        let body = to_bytes(response.into_body(), 4096)
            .await
            .expect("read body");

        let value: serde_json::Value = serde_json::from_slice(&body).expect("parse health JSON");

        assert_eq!(value["status"], "ok");
        assert_eq!(value["application"], "DocForge");
        assert_eq!(value["version"], VERSION);
    }

    #[tokio::test]
    async fn root_returns_ok() {
        let response = router()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("root request");

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn unknown_route_returns_not_found() {
        let response = router()
            .oneshot(
                Request::builder()
                    .uri("/missing")
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("unknown route request");

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}

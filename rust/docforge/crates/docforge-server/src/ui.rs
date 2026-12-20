use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};

const INDEX_HTML: &str = include_str!("../web/index.html");
const I18N_JS: &str = include_str!("../web/i18n.js");
const APP_JS: &str = include_str!("../web/app.js");
const STYLES_CSS: &str = include_str!("../web/styles.css");

pub(crate) async fn index() -> Response {
    let mut response = Html(INDEX_HTML).into_response();
    response.headers_mut().insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        ),
    );
    response.headers_mut().insert(
        HeaderName::from_static("cache-control"),
        HeaderValue::from_static("no-cache"),
    );
    response.headers_mut().insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    response
}

pub(crate) async fn i18n_js() -> Response {
    static_asset("text/javascript; charset=utf-8", I18N_JS)
}

pub(crate) async fn app_js() -> Response {
    static_asset("text/javascript; charset=utf-8", APP_JS)
}

pub(crate) async fn styles_css() -> Response {
    static_asset("text/css; charset=utf-8", STYLES_CSS)
}

fn static_asset(content_type: &'static str, content: &'static str) -> Response {
    let mut response = content.into_response();
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response.headers_mut().insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    response
}

pub(crate) async fn fallback(method: Method, uri: Uri) -> Response {
    if method != Method::GET
        || uri.path() == "/api"
        || uri.path().starts_with("/api/")
        || uri.path() == "/assets"
        || uri.path().starts_with("/assets/")
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    index().await.into_response()
}

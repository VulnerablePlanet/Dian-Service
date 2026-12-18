//! Consola web local, opcional y de solo lectura para auditar un despliegue de Dian-Service.
//!
//! No es parte de los crates que se consumen como librería. Utiliza directamente el mismo
//! PostgreSQL del despliegue y nunca escribe en él.

mod api;
pub mod auth;
pub mod error;

use auth::{security_headers_middleware, ConsoleState};
use axum::http::header::{HeaderValue, CACHE_CONTROL, CONTENT_TYPE};
use axum::http::StatusCode;
use axum::middleware::{self, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_CSS: &str = include_str!("../web/app.css");
const APP_JS: &str = include_str!("../web/app.js");
const FAVICON_SVG: &str = include_str!("../web/favicon.svg");

fn asset(body: &'static str, content_type: &'static str) -> Response {
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (
                CACHE_CONTROL,
                HeaderValue::from_static("no-cache, no-store, must-revalidate"),
            ),
        ],
        body,
    )
        .into_response()
}

async fn index() -> Response {
    asset(INDEX_HTML, "text/html; charset=utf-8")
}

async fn stylesheet() -> Response {
    asset(APP_CSS, "text/css; charset=utf-8")
}

async fn script() -> Response {
    asset(APP_JS, "application/javascript; charset=utf-8")
}

async fn favicon() -> Response {
    asset(FAVICON_SVG, "image/svg+xml")
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "UP", "mode": "read_only" }))
}

pub fn router(state: ConsoleState) -> Router {
    let api = Router::new()
        .route("/overview", get(api::overview))
        .route("/documents", get(api::documents))
        .route("/documents/:id", get(api::document_detail))
        .route("/documents/:id/xml/:kind", get(api::document_xml))
        .route("/activity", get(api::activity))
        .route("/incidents", get(api::incidents))
        .route("/tenants", get(api::tenants))
        .route("/numbering-ranges", get(api::numbering_ranges))
        .route("/webhooks", get(api::webhooks))
        .route("/audit", get(api::audit))
        .route("/meta", get(api::meta))
        .route_layer(from_fn_with_state(state.clone(), auth::require_token))
        .with_state(state);

    Router::new()
        .route("/", get(index))
        .route("/assets/app.css", get(stylesheet))
        .route("/assets/app.js", get(script))
        .route("/favicon.svg", get(favicon))
        .route("/healthz", get(health))
        .nest("/api", api)
        .layer(middleware::from_fn(security_headers_middleware))
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    fn test_state() -> ConsoleState {
        // La construcción del pool no abre conexiones hasta la primera consulta.
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://postgres:postgres@127.0.0.1:1/dian")
            .expect("valid pool configuration");
        ConsoleState {
            pool,
            token_hash: auth::hash_token("test-token").into(),
            version: "test",
        }
    }

    #[tokio::test]
    async fn static_assets_are_served_with_security_headers() {
        let response = router(test_state())
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("default-src 'self'"));
        assert_eq!(response.headers()["x-frame-options"], "DENY");
    }

    #[tokio::test]
    async fn api_requires_a_token() {
        let response = router(test_state())
            .oneshot(Request::get("/api/overview").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn loopback_detection_is_explicit() {
        assert!(auth::is_loopback(&"127.0.0.1:8090".parse().unwrap()));
        assert!(auth::is_loopback(&"[::1]:8090".parse().unwrap()));
        assert!(!auth::is_loopback(&"0.0.0.0:8090".parse().unwrap()));
    }
}

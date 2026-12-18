use crate::error::ConsoleError;
use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use core_domain::api_keys::{constant_time_eq, hash};
use rand::RngCore;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Clone)]
pub struct ConsoleState {
    pub pool: PgPool,
    pub token_hash: Arc<str>,
    pub version: &'static str,
}

/// Genera un token efímero de alta entropía para una consola limitada a loopback.
pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{:02x}", byte)).collect()
}

pub fn hash_token(token: &str) -> String {
    hash(token)
}

pub async fn require_token(
    State(state): State<ConsoleState>,
    request: Request,
    next: Next,
) -> Result<Response, ConsoleError> {
    let token = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or(ConsoleError::Unauthorized)?;

    if !constant_time_eq(hash_token(token).as_bytes(), state.token_hash.as_bytes()) {
        return Err(ConsoleError::Unauthorized);
    }

    Ok(next.run(request).await)
}

pub fn is_loopback(addr: &std::net::SocketAddr) -> bool {
    addr.ip().is_loopback()
}

pub fn security_headers(response: &mut Response) {
    let headers = response.headers_mut();
    headers.insert(
        "content-security-policy",
        axum::http::HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
             img-src 'self' data:; connect-src 'self'; font-src 'self'; frame-ancestors 'none'; \
             base-uri 'none'; form-action 'self'",
        ),
    );
    headers.insert(
        "x-content-type-options",
        axum::http::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        "x-frame-options",
        axum::http::HeaderValue::from_static("DENY"),
    );
    headers.insert(
        "referrer-policy",
        axum::http::HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
}

pub async fn security_headers_middleware(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    security_headers(&mut response);
    response
}

pub fn unauthorized_status() -> StatusCode {
    StatusCode::UNAUTHORIZED
}

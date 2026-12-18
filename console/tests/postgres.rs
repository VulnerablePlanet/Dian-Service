//! Prueba de integración de la consola contra PostgreSQL real.
//! Requiere `TEST_DATABASE_URL`; sin la variable se omite, igual que las pruebas de infra-postgres.

use axum::body::Body;
use axum::http::header::AUTHORIZATION;
use axum::http::{Request, StatusCode};
use axum::Router;
use dian_console::auth::{hash_token, ConsoleState};
use dian_console::router;
use http_body_util::BodyExt;
use infra_postgres::MIGRATOR;
use serde_json::Value;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{ConnectOptions, PgPool};
use std::str::FromStr;
use tower::ServiceExt;
use uuid::Uuid;

async fn fixture() -> Option<PgPool> {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        eprintln!("TEST_DATABASE_URL not set: skipping console PostgreSQL integration test");
        return None;
    };
    let admin = PgConnectOptions::from_str(&url).expect("valid TEST_DATABASE_URL");
    let name = format!("dian_console_test_{}", Uuid::new_v4().simple());
    let mut connection = admin.connect().await.expect("connect to admin database");
    sqlx::query(&format!("CREATE DATABASE {}", name))
        .execute(&mut connection)
        .await
        .expect("create isolated database");
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect_with(admin.database(&name))
        .await
        .expect("connect to isolated database");
    MIGRATOR.run(&pool).await.expect("migrations apply cleanly");
    Some(pool)
}

fn app(pool: PgPool) -> Router {
    router(ConsoleState {
        pool,
        token_hash: hash_token("console-integration-token-0123456789").into(),
        version: "test",
    })
}

async fn json(response: axum::response::Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).expect("JSON response")
}

#[tokio::test]
async fn overview_detail_and_download_work_and_redact_secrets() {
    let Some(pool) = fixture().await else {
        return;
    };
    let tenant_id = Uuid::new_v4();
    let document_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO tenants (id, tax_id, registration_name, tax_regime, reception_email)
         VALUES ($1, '900123456', 'Consola SAS', 'Simple', 'audit@consola.test')",
    )
    .bind(tenant_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO documents
            (id, tenant_id, direction, issuer_nit, document_type, prefix, document_number,
             cufe_cude, payload, original_xml, signed_xml, status, created_at)
         VALUES ($1, $2, 'outbound', '', 'invoice', 'FE', 42, $3, $4,
                 '<Invoice>original</Invoice>', '<Invoice>firmado</Invoice>', 'dian_accepted', now())",
    )
    .bind(document_id)
    .bind(tenant_id)
    .bind("a".repeat(96))
    .bind(serde_json::json!({
        "customer_email": "cliente@consola.test",
        "software_pin": "pin-que-no-debe-salir",
        "technical_key": "llave-que-no-debe-salir"
    }))
    .execute(&pool)
    .await
    .unwrap();

    let app = app(pool);
    let auth = "Bearer console-integration-token-0123456789";
    let overview = app
        .clone()
        .oneshot(
            Request::get("/api/overview")
                .header(AUTHORIZATION, auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(overview.status(), StatusCode::OK);
    let overview = json(overview).await;
    assert_eq!(overview["documents"]["total"], 1);
    assert_eq!(overview["documents"]["accepted"], 1);
    assert_eq!(overview["activity_24h"].as_array().unwrap().len(), 24);

    let detail = app
        .clone()
        .oneshot(
            Request::get(format!("/api/documents/{document_id}"))
                .header(AUTHORIZATION, auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(detail.status(), StatusCode::OK);
    let detail = json(detail).await;
    assert_eq!(detail["document"]["prefix"], "FE");
    assert!(detail["document"]["payload"].get("software_pin").is_none());
    assert!(detail["document"]["payload"].get("technical_key").is_none());
    assert!(!detail.to_string().contains("pin-que-no-debe-salir"));
    assert!(!detail.to_string().contains("llave-que-no-debe-salir"));

    let downloaded = app
        .oneshot(
            Request::get(format!("/api/documents/{document_id}/xml/signed"))
                .header(AUTHORIZATION, auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(downloaded.status(), StatusCode::OK);
    let bytes = downloaded.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], b"<Invoice>firmado</Invoice>");
}

use crate::auth::ConsoleState;
use crate::error::ConsoleError;
use axum::extract::{Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;
use uuid::Uuid;

const VALID_STATUSES: &[&str] = &[
    "draft",
    "received_unverified",
    "pending",
    "sent_dian",
    "dian_accepted",
    "dian_rejected",
    "contingency_pending",
    "contingency_sent",
    "processing_failed",
];

fn bounded_limit(limit: Option<i64>, default: i64, max: i64) -> i64 {
    limit.unwrap_or(default).clamp(1, max)
}

fn optional_search(value: Option<String>) -> Result<Option<String>, ConsoleError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let value = value.trim().to_string();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > 120 {
        return Err(ConsoleError::BadRequest(
            "La busqueda admite como maximo 120 caracteres".to_string(),
        ));
    }
    Ok(Some(value))
}

fn redact_payload(payload: &mut Value) {
    if let Some(object) = payload.as_object_mut() {
        object.remove("software_pin");
        object.remove("technical_key");
    }
}

#[derive(Serialize, FromRow)]
struct DocumentCounts {
    total: i64,
    accepted: i64,
    pending: i64,
    rejected: i64,
    failed: i64,
    contingency: i64,
    sent: i64,
    unverified: i64,
}

#[derive(Serialize, FromRow)]
struct JobCounts {
    ready: i64,
    scheduled: i64,
    running: i64,
    dead: i64,
    stalled: i64,
}

#[derive(Serialize, FromRow)]
struct DeliveryCounts {
    queued: i64,
    running: i64,
    delivered: i64,
    dead: i64,
}

#[derive(Serialize, FromRow)]
struct CertificateCounts {
    active: i64,
    expiring_30d: i64,
    expired_active: i64,
}

#[derive(Serialize, FromRow)]
struct ActivityBucket {
    bucket: DateTime<Utc>,
    accepted: i64,
    rejected: i64,
    errors: i64,
    sent: i64,
}

#[derive(Serialize)]
pub struct Overview {
    generated_at: DateTime<Utc>,
    tenants: i64,
    documents: DocumentCounts,
    jobs: JobCounts,
    deliveries: DeliveryCounts,
    certificates: CertificateCounts,
    activity_24h: Vec<ActivityBucket>,
}

pub async fn overview(State(state): State<ConsoleState>) -> Result<Json<Overview>, ConsoleError> {
    let documents = sqlx::query_as::<_, DocumentCounts>(
        "SELECT count(*)::bigint AS total,
                count(*) FILTER (WHERE status = 'dian_accepted')::bigint AS accepted,
                count(*) FILTER (WHERE status = 'pending')::bigint AS pending,
                count(*) FILTER (WHERE status = 'dian_rejected')::bigint AS rejected,
                count(*) FILTER (WHERE status = 'processing_failed')::bigint AS failed,
                count(*) FILTER (WHERE status IN ('contingency_pending', 'contingency_sent'))::bigint AS contingency,
                count(*) FILTER (WHERE status = 'sent_dian')::bigint AS sent,
                count(*) FILTER (WHERE status = 'received_unverified')::bigint AS unverified
         FROM documents",
    )
    .fetch_one(&state.pool)
    .await?;

    let jobs = sqlx::query_as::<_, JobCounts>(
        "SELECT count(*) FILTER (WHERE status = 'queued' AND run_at <= now())::bigint AS ready,
                count(*) FILTER (WHERE status = 'queued' AND run_at > now())::bigint AS scheduled,
                count(*) FILTER (WHERE status = 'running')::bigint AS running,
                count(*) FILTER (WHERE status = 'dead')::bigint AS dead,
                count(*) FILTER (WHERE status = 'running' AND locked_until < now())::bigint AS stalled
         FROM jobs",
    )
    .fetch_one(&state.pool)
    .await?;

    let deliveries = sqlx::query_as::<_, DeliveryCounts>(
        "SELECT count(*) FILTER (WHERE status = 'queued')::bigint AS queued,
                count(*) FILTER (WHERE status = 'running')::bigint AS running,
                count(*) FILTER (WHERE status = 'delivered')::bigint AS delivered,
                count(*) FILTER (WHERE status = 'dead')::bigint AS dead
         FROM webhook_deliveries",
    )
    .fetch_one(&state.pool)
    .await?;

    let certificates = sqlx::query_as::<_, CertificateCounts>(
        "SELECT count(*) FILTER (WHERE status = 'active')::bigint AS active,
                count(*) FILTER (WHERE status = 'active' AND expiration_date > now()
                                   AND expiration_date <= now() + interval '30 days')::bigint AS expiring_30d,
                count(*) FILTER (WHERE status = 'active' AND expiration_date <= now())::bigint AS expired_active
         FROM certificates",
    )
    .fetch_one(&state.pool)
    .await?;

    let tenants: i64 = sqlx::query_scalar("SELECT count(*)::bigint FROM tenants")
        .fetch_one(&state.pool)
        .await?;

    let activity_24h = sqlx::query_as::<_, ActivityBucket>(
        "WITH buckets AS (
             SELECT generate_series(
                 date_trunc('hour', now()) - interval '23 hours',
                 date_trunc('hour', now()),
                 interval '1 hour'
             ) AS bucket
         )
         SELECT b.bucket,
                count(e.id) FILTER (WHERE e.event_status = 'accepted')::bigint AS accepted,
                count(e.id) FILTER (WHERE e.event_status = 'rejected')::bigint AS rejected,
                count(e.id) FILTER (WHERE e.event_status = 'error')::bigint AS errors,
                count(e.id) FILTER (WHERE e.event_status = 'sent')::bigint AS sent
         FROM buckets b
         LEFT JOIN dian_events e
           ON e.created_at >= b.bucket AND e.created_at < b.bucket + interval '1 hour'
         GROUP BY b.bucket
         ORDER BY b.bucket",
    )
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(Overview {
        generated_at: Utc::now(),
        tenants,
        documents,
        jobs,
        deliveries,
        certificates,
        activity_24h,
    }))
}

#[derive(Debug, Deserialize)]
pub struct DocumentQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    tenant_id: Option<Uuid>,
    status: Option<String>,
    direction: Option<String>,
    q: Option<String>,
}

#[derive(Serialize, FromRow)]
pub struct DocumentRow {
    id: Uuid,
    tenant_id: Uuid,
    tenant_name: String,
    tenant_tax_id: String,
    direction: String,
    issuer_nit: String,
    document_type: String,
    prefix: String,
    document_number: i32,
    cufe_cude: String,
    status: String,
    created_at: DateTime<Utc>,
    has_signed_xml: bool,
    #[serde(skip_serializing)]
    total: i64,
}

#[derive(Serialize)]
pub struct Paged<T: Serialize> {
    items: Vec<T>,
    total: i64,
    limit: i64,
    offset: i64,
}

const DOCUMENT_SELECT: &str = "SELECT d.id, d.tenant_id, t.registration_name AS tenant_name,
        t.tax_id AS tenant_tax_id, d.direction, d.issuer_nit,
        d.document_type::text AS document_type, d.prefix, d.document_number,
        d.cufe_cude, d.status::text AS status, d.created_at,
        (d.signed_xml IS NOT NULL) AS has_signed_xml";

pub async fn documents(
    State(state): State<ConsoleState>,
    Query(query): Query<DocumentQuery>,
) -> Result<Json<Paged<DocumentRow>>, ConsoleError> {
    let limit = bounded_limit(query.limit, 25, 100);
    let offset = query.offset.unwrap_or(0).max(0);
    if let Some(status) = query.status.as_deref() {
        if !VALID_STATUSES.contains(&status) {
            return Err(ConsoleError::BadRequest(
                "Estado de documento desconocido".to_string(),
            ));
        }
    }
    if let Some(direction) = query.direction.as_deref() {
        if !matches!(direction, "inbound" | "outbound") {
            return Err(ConsoleError::BadRequest(
                "Direccion de documento invalida".to_string(),
            ));
        }
    }
    let search = optional_search(query.q)?;
    let status = query.status.filter(|value| !value.is_empty());
    let direction = query.direction.filter(|value| !value.is_empty());

    let sql = format!(
        "{DOCUMENT_SELECT}, count(*) OVER() AS total
         FROM documents d
         JOIN tenants t ON t.id = d.tenant_id
         WHERE ($1::uuid IS NULL OR d.tenant_id = $1)
           AND ($2::text IS NULL OR d.status::text = $2)
           AND ($3::text IS NULL OR d.direction = $3)
           AND ($4::text IS NULL OR d.prefix ILIKE $4 || '%'
                OR d.cufe_cude ILIKE $4 || '%'
                OR (d.prefix || d.document_number::text) ILIKE $4 || '%'
                OR d.document_number::text = $4
                OR t.tax_id = $4
                OR t.registration_name ILIKE '%' || $4 || '%')
         ORDER BY d.created_at DESC, d.id DESC
         LIMIT $5 OFFSET $6"
    );
    let rows = sqlx::query_as::<_, DocumentRow>(&sql)
        .bind(query.tenant_id)
        .bind(status)
        .bind(direction)
        .bind(search)
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.pool)
        .await?;
    let total = rows.first().map(|row| row.total).unwrap_or(0);
    Ok(Json(Paged {
        items: rows,
        total,
        limit,
        offset,
    }))
}

#[derive(Serialize, FromRow)]
struct DocumentDetailRow {
    id: Uuid,
    tenant_id: Uuid,
    tenant_name: String,
    tenant_tax_id: String,
    direction: String,
    issuer_nit: String,
    document_type: String,
    prefix: String,
    document_number: i32,
    cufe_cude: String,
    status: String,
    created_at: DateTime<Utc>,
    has_signed_xml: bool,
    has_original_xml: bool,
    payload: Value,
}

#[derive(Serialize, FromRow)]
struct EventRow {
    id: Uuid,
    event_status: String,
    dian_response_code: Option<String>,
    dian_response_message: Option<String>,
    soap_trace_id: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize, FromRow)]
struct JobRow {
    id: Uuid,
    kind: String,
    status: String,
    attempts: i32,
    max_attempts: i32,
    last_error: Option<String>,
    run_at: DateTime<Utc>,
    locked_until: Option<DateTime<Utc>>,
    locked_by: Option<String>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize, FromRow)]
struct DeliveryRow {
    id: Uuid,
    webhook_id: Uuid,
    target_url: String,
    event_type: String,
    status: String,
    attempts: i32,
    max_attempts: i32,
    last_error: Option<String>,
    last_status_code: Option<i32>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

pub async fn document_detail(
    State(state): State<ConsoleState>,
    Path(document_id): Path<Uuid>,
) -> Result<Json<Value>, ConsoleError> {
    let mut document = sqlx::query_as::<_, DocumentDetailRow>(
        "SELECT d.id, d.tenant_id, t.registration_name AS tenant_name, t.tax_id AS tenant_tax_id,
                d.direction, d.issuer_nit, d.document_type::text AS document_type, d.prefix,
                d.document_number, d.cufe_cude, d.status::text AS status, d.created_at,
                (d.signed_xml IS NOT NULL) AS has_signed_xml,
                (d.original_xml IS NOT NULL) AS has_original_xml, d.payload
         FROM documents d JOIN tenants t ON t.id = d.tenant_id
         WHERE d.id = $1",
    )
    .bind(document_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| ConsoleError::NotFound(format!("Documento {} no encontrado", document_id)))?;
    redact_payload(&mut document.payload);

    let events = sqlx::query_as::<_, EventRow>(
        "SELECT id, event_status::text AS event_status, dian_response_code,
                dian_response_message, soap_trace_id, created_at
         FROM dian_events WHERE document_id = $1 ORDER BY created_at ASC, id ASC",
    )
    .bind(document_id)
    .fetch_all(&state.pool)
    .await?;
    let jobs = sqlx::query_as::<_, JobRow>(
        "SELECT id, kind::text AS kind, status::text AS status, attempts, max_attempts,
                last_error, run_at, locked_until, locked_by, updated_at
         FROM jobs WHERE document_id = $1 ORDER BY created_at DESC",
    )
    .bind(document_id)
    .fetch_all(&state.pool)
    .await?;
    let deliveries = sqlx::query_as::<_, DeliveryRow>(
        "SELECT d.id, d.webhook_id, w.target_url, d.event_type, d.status::text AS status,
                d.attempts, d.max_attempts, d.last_error, d.last_status_code,
                d.created_at, d.updated_at
         FROM webhook_deliveries d JOIN webhooks w ON w.id = d.webhook_id
         WHERE d.document_id = $1 ORDER BY d.created_at DESC",
    )
    .bind(document_id)
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(json!({
        "document": document,
        "events": events,
        "jobs": jobs,
        "deliveries": deliveries,
    })))
}

pub async fn document_xml(
    State(state): State<ConsoleState>,
    Path((document_id, kind)): Path<(Uuid, String)>,
) -> Result<Response, ConsoleError> {
    if !matches!(kind.as_str(), "original" | "signed") {
        return Err(ConsoleError::BadRequest(
            "Tipo de XML invalido; use original o signed".to_string(),
        ));
    }
    #[derive(FromRow)]
    struct XmlRow {
        original_xml: Option<String>,
        signed_xml: Option<String>,
    }
    let row =
        sqlx::query_as::<_, XmlRow>("SELECT original_xml, signed_xml FROM documents WHERE id = $1")
            .bind(document_id)
            .fetch_optional(&state.pool)
            .await?
            .ok_or_else(|| {
                ConsoleError::NotFound(format!("Documento {} no encontrado", document_id))
            })?;
    let xml = if kind == "signed" {
        row.signed_xml
    } else {
        row.original_xml
    }
    .ok_or_else(|| ConsoleError::NotFound(format!("El documento no tiene XML {}", kind)))?;
    Ok((
        StatusCode::OK,
        [
            (CONTENT_TYPE, "application/xml; charset=utf-8".to_string()),
            (
                CONTENT_DISPOSITION,
                format!(
                    "attachment; filename=\"document-{}-{}.xml\"",
                    document_id, kind
                ),
            ),
        ],
        xml,
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
pub struct ActivityQuery {
    limit: Option<i64>,
}

#[derive(Serialize, FromRow)]
pub struct ActivityRow {
    id: Uuid,
    document_id: Uuid,
    event_status: String,
    dian_response_code: Option<String>,
    dian_response_message: Option<String>,
    soap_trace_id: Option<String>,
    created_at: DateTime<Utc>,
    document_type: String,
    prefix: String,
    document_number: i32,
    tenant_name: String,
}

pub async fn activity(
    State(state): State<ConsoleState>,
    Query(query): Query<ActivityQuery>,
) -> Result<Json<Vec<ActivityRow>>, ConsoleError> {
    let limit = bounded_limit(query.limit, 50, 200);
    let rows = sqlx::query_as::<_, ActivityRow>(
        "SELECT e.id, e.document_id, e.event_status::text AS event_status,
                e.dian_response_code, e.dian_response_message, e.soap_trace_id, e.created_at,
                d.document_type::text AS document_type, d.prefix, d.document_number,
                t.registration_name AS tenant_name
         FROM dian_events e
         JOIN documents d ON d.id = e.document_id
         JOIN tenants t ON t.id = d.tenant_id
         ORDER BY e.created_at DESC, e.id DESC
         LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(rows))
}

#[derive(Serialize, FromRow)]
struct IncidentJobRow {
    id: Uuid,
    kind: String,
    status: String,
    document_id: Uuid,
    tenant_name: String,
    attempts: i32,
    max_attempts: i32,
    last_error: Option<String>,
    run_at: DateTime<Utc>,
    locked_until: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize, FromRow)]
struct IncidentDeliveryRow {
    id: Uuid,
    webhook_id: Uuid,
    document_id: Uuid,
    tenant_name: String,
    target_url: String,
    event_type: String,
    status: String,
    attempts: i32,
    max_attempts: i32,
    last_error: Option<String>,
    last_status_code: Option<i32>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize, FromRow)]
struct IncidentDocumentRow {
    id: Uuid,
    tenant_name: String,
    document_type: String,
    prefix: String,
    document_number: i32,
    status: String,
    created_at: DateTime<Utc>,
}

pub async fn incidents(State(state): State<ConsoleState>) -> Result<Json<Value>, ConsoleError> {
    let job_select = "SELECT j.id, j.kind::text AS kind, j.status::text AS status,
            j.document_id, t.registration_name AS tenant_name, j.attempts, j.max_attempts,
            j.last_error, j.run_at, j.locked_until, j.updated_at
        FROM jobs j
        JOIN documents d ON d.id = j.document_id
        JOIN tenants t ON t.id = d.tenant_id";
    let dead_jobs = sqlx::query_as::<_, IncidentJobRow>(&format!(
        "{job_select} WHERE j.status = 'dead' ORDER BY j.updated_at DESC LIMIT 100"
    ))
    .fetch_all(&state.pool)
    .await?;
    let stalled_jobs = sqlx::query_as::<_, IncidentJobRow>(&format!(
        "{job_select} WHERE j.status = 'running' AND j.locked_until < now()
         ORDER BY j.locked_until ASC LIMIT 100"
    ))
    .fetch_all(&state.pool)
    .await?;
    let dead_deliveries = sqlx::query_as::<_, IncidentDeliveryRow>(
        "SELECT d.id, d.webhook_id, d.document_id, t.registration_name AS tenant_name,
                w.target_url, d.event_type, d.status::text AS status, d.attempts,
                d.max_attempts, d.last_error, d.last_status_code, d.updated_at
         FROM webhook_deliveries d
         JOIN webhooks w ON w.id = d.webhook_id
         JOIN tenants t ON t.id = w.tenant_id
         WHERE d.status = 'dead' ORDER BY d.updated_at DESC LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await?;
    let attention_documents = sqlx::query_as::<_, IncidentDocumentRow>(
        "SELECT d.id, t.registration_name AS tenant_name, d.document_type::text AS document_type,
                d.prefix, d.document_number, d.status::text AS status, d.created_at
         FROM documents d JOIN tenants t ON t.id = d.tenant_id
         WHERE d.status IN ('dian_rejected', 'processing_failed', 'contingency_pending',
                            'contingency_sent', 'received_unverified')
         ORDER BY d.created_at DESC LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(json!({
        "dead_jobs": dead_jobs,
        "stalled_jobs": stalled_jobs,
        "dead_deliveries": dead_deliveries,
        "attention_documents": attention_documents,
    })))
}

#[derive(Serialize, FromRow)]
pub struct TenantRow {
    id: Uuid,
    tax_id: String,
    registration_name: String,
    tax_regime: String,
    reception_email: String,
    created_at: DateTime<Utc>,
    active_api_keys: i64,
    document_count: i64,
    last_document_at: Option<DateTime<Utc>>,
    certificate_id: Option<Uuid>,
    vault_reference_path: Option<String>,
    thumbprint: Option<String>,
    expiration_date: Option<DateTime<Utc>>,
    certificate_status: Option<String>,
}

pub async fn tenants(
    State(state): State<ConsoleState>,
) -> Result<Json<Vec<TenantRow>>, ConsoleError> {
    let rows = sqlx::query_as::<_, TenantRow>(
        "SELECT t.id, t.tax_id, t.registration_name, t.tax_regime, t.reception_email, t.created_at,
                (SELECT count(*)::bigint FROM api_keys k
                  WHERE k.tenant_id = t.id AND k.revoked_at IS NULL) AS active_api_keys,
                (SELECT count(*)::bigint FROM documents d WHERE d.tenant_id = t.id) AS document_count,
                (SELECT max(d.created_at) FROM documents d WHERE d.tenant_id = t.id) AS last_document_at,
                c.id AS certificate_id, c.vault_reference_path, c.thumbprint,
                c.expiration_date, c.status::text AS certificate_status
         FROM tenants t
         LEFT JOIN LATERAL (
             SELECT c.id, c.vault_reference_path, c.thumbprint, c.expiration_date, c.status
             FROM certificates c
             WHERE c.tenant_id = t.id AND c.status = 'active'
             ORDER BY c.expiration_date DESC LIMIT 1
         ) c ON TRUE
         ORDER BY t.registration_name, t.id",
    )
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(rows))
}

#[derive(Serialize, FromRow)]
pub struct NumberingRangeRow {
    id: Uuid,
    tenant_id: Uuid,
    tenant_name: String,
    document_type: String,
    prefix: String,
    from_number: i32,
    to_number: i32,
    current_counter: i32,
    remaining: i64,
    valid_date_from: DateTime<Utc>,
    valid_date_to: DateTime<Utc>,
}

pub async fn numbering_ranges(
    State(state): State<ConsoleState>,
) -> Result<Json<Vec<NumberingRangeRow>>, ConsoleError> {
    let rows = sqlx::query_as::<_, NumberingRangeRow>(
        "SELECT r.id, r.tenant_id, t.registration_name AS tenant_name,
                r.document_type::text AS document_type, r.prefix, r.from_number, r.to_number,
                r.current_counter, GREATEST(r.to_number - r.current_counter, 0)::bigint AS remaining,
                r.valid_date_from, r.valid_date_to
         FROM numbering_ranges r JOIN tenants t ON t.id = r.tenant_id
         ORDER BY t.registration_name, r.document_type::text, r.valid_date_from DESC",
    )
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(rows))
}

#[derive(Serialize, FromRow)]
struct WebhookRow {
    id: Uuid,
    tenant_id: Uuid,
    tenant_name: String,
    target_url: String,
    event_type: String,
    status: String,
    total_deliveries: i64,
    dead_deliveries: i64,
}

#[derive(Serialize, FromRow)]
struct WebhookDeliveryRow {
    id: Uuid,
    document_id: Uuid,
    webhook_id: Uuid,
    tenant_name: String,
    target_url: String,
    event_type: String,
    status: String,
    attempts: i32,
    max_attempts: i32,
    last_error: Option<String>,
    last_status_code: Option<i32>,
    updated_at: DateTime<Utc>,
}

pub async fn webhooks(State(state): State<ConsoleState>) -> Result<Json<Value>, ConsoleError> {
    let subscriptions = sqlx::query_as::<_, WebhookRow>(
        "SELECT w.id, w.tenant_id, t.registration_name AS tenant_name, w.target_url,
                w.event_type, w.subscription_status::text AS status,
                count(d.id)::bigint AS total_deliveries,
                count(d.id) FILTER (WHERE d.status = 'dead')::bigint AS dead_deliveries
         FROM webhooks w
         JOIN tenants t ON t.id = w.tenant_id
         LEFT JOIN webhook_deliveries d ON d.webhook_id = w.id
         GROUP BY w.id, t.registration_name
         ORDER BY t.registration_name, w.id LIMIT 200",
    )
    .fetch_all(&state.pool)
    .await?;
    let deliveries = sqlx::query_as::<_, WebhookDeliveryRow>(
        "SELECT d.id, d.document_id, d.webhook_id, t.registration_name AS tenant_name,
                w.target_url, d.event_type, d.status::text AS status, d.attempts,
                d.max_attempts, d.last_error, d.last_status_code, d.updated_at
         FROM webhook_deliveries d
         JOIN webhooks w ON w.id = d.webhook_id
         JOIN tenants t ON t.id = w.tenant_id
         ORDER BY d.updated_at DESC, d.id DESC LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(json!({
        "subscriptions": subscriptions,
        "deliveries": deliveries,
    })))
}

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    limit: Option<i64>,
}

#[derive(Serialize, FromRow)]
pub struct AuditRow {
    id: Uuid,
    action: String,
    tenant_id: Option<Uuid>,
    tenant_name: Option<String>,
    subject_id: Option<Uuid>,
    details: Value,
    created_at: DateTime<Utc>,
}

pub async fn audit(
    State(state): State<ConsoleState>,
    Query(query): Query<AuditQuery>,
) -> Result<Json<Vec<AuditRow>>, ConsoleError> {
    let limit = bounded_limit(query.limit, 100, 200);
    let rows = sqlx::query_as::<_, AuditRow>(
        "SELECT a.id, a.action, a.tenant_id, t.registration_name AS tenant_name,
                a.subject_id, a.details, a.created_at
         FROM admin_audit_log a LEFT JOIN tenants t ON t.id = a.tenant_id
         ORDER BY a.created_at DESC, a.id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(rows))
}

pub async fn meta(State(state): State<ConsoleState>) -> Json<Value> {
    Json(json!({
        "version": state.version,
        "read_only": true,
        "generated_at": Utc::now(),
    }))
}

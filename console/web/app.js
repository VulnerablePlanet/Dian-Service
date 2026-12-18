'use strict';

const TOKEN_KEY = 'dian_console_token';
const OVERVIEW_REFRESH_MS = 5000;

const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];

const state = {
  token: sessionStorage.getItem(TOKEN_KEY) || '',
  view: 'overview',
  refreshTimer: null,
  busy: false,
  filters: { q: '', tenant_id: '', status: '', direction: '' },
  documents: { items: [], total: 0, limit: 25, offset: 0 },
  tenants: [],
  tenantsLoaded: false,
  lastUpdated: null,
  toastTimer: null,
};

class UnauthorizedError extends Error {}

const VIEW_META = {
  overview: ['Resumen', 'Estado operativo del despliegue'],
  documents: ['Documentos', 'Trazabilidad de comprobantes emitidos y recibidos'],
  incidents: ['Incidencias', 'Trabajos, entregas y documentos que requieren atención'],
  tenants: ['Empresas', 'Certificados, capacidad y rangos de numeración'],
  webhooks: ['Webhooks', 'Suscripciones y último estado de entrega'],
  audit: ['Auditoría', 'Acciones administrativas registradas'],
};

const STATUS = {
  dian_accepted: ['Aceptado', 'ok'],
  dian_rejected: ['Rechazado', 'bad'],
  pending: ['Pendiente', 'warn'],
  sent_dian: ['Enviado a DIAN', 'info'],
  contingency_pending: ['Contingencia', 'warn'],
  contingency_sent: ['Contingencia enviada', 'info'],
  processing_failed: ['Fallo local', 'bad'],
  received_unverified: ['No verificado', 'violet'],
  draft: ['Borrador', 'neutral'],
  queued: ['En cola', 'neutral'],
  scheduled: ['Programado', 'info'],
  running: ['En ejecución', 'info'],
  done: ['Completado', 'ok'],
  dead: ['Muerto', 'bad'],
  delivered: ['Entregado', 'ok'],
  accepted: ['Aceptado', 'ok'],
  rejected: ['Rechazado', 'bad'],
  error: ['Error', 'bad'],
  sent: ['Enviado', 'info'],
  active: ['Activo', 'ok'],
  inactive: ['Inactivo', 'neutral'],
};

const EVENT_LABEL = {
  accepted: 'Aceptado por la DIAN',
  rejected: 'Rechazado por la DIAN',
  error: 'Error de procesamiento',
  sent: 'Envío asíncrono registrado',
};

const DOCUMENT_TYPE = {
  invoice: 'Factura',
  credit_note: 'Nota crédito',
  debit_note: 'Nota débito',
  support_document: 'Documento soporte',
  payroll: 'Nómina',
};

const DIRECTION = { outbound: 'Emitido', inbound: 'Recibido' };

function esc(value) {
  return String(value ?? '').replace(/[&<>"']/g, (char) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
  }[char]));
}

function formatDate(value) {
  if (!value) return '—';
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return esc(value);
  return new Intl.DateTimeFormat('es-CO', {
    dateStyle: 'medium', timeStyle: 'short',
  }).format(date);
}

function formatTime(value) {
  if (!value) return '—';
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return '—';
  return new Intl.DateTimeFormat('es-CO', {
    hour: '2-digit', minute: '2-digit', second: '2-digit',
  }).format(date);
}

function shortId(value) {
  return value ? String(value).slice(0, 8) : '—';
}

function statusBadge(status) {
  const [label, tone] = STATUS[status] || [String(status || '—').replaceAll('_', ' '), 'neutral'];
  return `<span class="badge ${tone}">${esc(label)}</span>`;
}

function docLabel(doc) {
  return `${doc.prefix || ''}${doc.document_number ?? ''}`;
}

function jsonBlock(value) {
  return `<pre class="json-view">${esc(JSON.stringify(value, null, 2))}</pre>`;
}

function detailFact(label, value, mono = false) {
  return `<div class="detail-fact"><small>${esc(label)}</small>${mono
    ? `<code>${esc(value ?? '—')}</code>`
    : `<strong>${esc(value ?? '—')}</strong>`}</div>`;
}

function showLogin(message = '') {
  stopAutoRefresh();
  $('#app-view').hidden = true;
  $('#login-view').hidden = false;
  const error = $('#login-error');
  error.textContent = message;
  error.hidden = !message;
  $('#token-input').value = '';
  $('#token-input').focus();
}

function showApp() {
  $('#login-view').hidden = true;
  $('#app-view').hidden = false;
}

function handleUnauthorized() {
  state.token = '';
  sessionStorage.removeItem(TOKEN_KEY);
  closeDrawer();
  showLogin('El token no es válido o la consola se reinició. Use el token actual de la terminal.');
}

async function api(path) {
  const response = await fetch(path, {
    headers: { Authorization: `Bearer ${state.token}`, Accept: 'application/json' },
    cache: 'no-store',
  });
  if (response.status === 401) {
    handleUnauthorized();
    throw new UnauthorizedError('Sesión no autorizada');
  }
  let payload = null;
  const contentType = response.headers.get('content-type') || '';
  if (contentType.includes('json')) payload = await response.json();
  if (!response.ok) {
    throw new Error(payload?.error?.message || `Error HTTP ${response.status}`);
  }
  return payload;
}

function setLoading(text = 'Cargando auditoría…') {
  $('#main').innerHTML = `<section class="loading-panel"><span class="spinner" aria-hidden="true"></span><span>${esc(text)}</span></section>`;
}

function showError(error) {
  if (error instanceof UnauthorizedError) return;
  $('#main').innerHTML = `<section class="error-panel" role="alert"><strong>No se pudo cargar esta vista</strong>${esc(error.message || error)}</section>`;
  setLive('Sin conexión', true);
}

function showToast(message) {
  const toast = $('#toast');
  toast.textContent = message;
  toast.hidden = false;
  clearTimeout(state.toastTimer);
  state.toastTimer = setTimeout(() => { toast.hidden = true; }, 3800);
}

function setLive(text, paused = false) {
  $('#live-text').textContent = text;
  $('#live-indicator').classList.toggle('paused', paused);
}

function markUpdated() {
  state.lastUpdated = new Date();
  if (state.view === 'overview') {
    setLive(`En vivo · ${formatTime(state.lastUpdated)}`);
  } else {
    setLive(`Actualizado · ${formatTime(state.lastUpdated)}`, true);
  }
}

function stopAutoRefresh() {
  if (state.refreshTimer) {
    clearInterval(state.refreshTimer);
    state.refreshTimer = null;
  }
}

function startAutoRefresh() {
  stopAutoRefresh();
  state.refreshTimer = setInterval(() => {
    if (state.view === 'overview') void loadOverview({ silent: true });
  }, OVERVIEW_REFRESH_MS);
}

function setIncidentBadge(count) {
  const badge = $('#incidents-badge');
  badge.textContent = String(count);
  badge.hidden = count <= 0;
}

function kpi(label, value, note, tone = '') {
  return `<article class="kpi">
    <p class="kpi-label"><span class="kpi-dot ${tone}"></span>${esc(label)}</p>
    <p class="kpi-value">${esc(value)}</p>
    <p class="kpi-note">${note}</p>
  </article>`;
}

function renderOverview(data, activity) {
  const d = data.documents;
  const j = data.jobs;
  const w = data.deliveries;
  const c = data.certificates;
  const attention = j.dead + j.stalled + w.dead + d.failed + d.rejected + d.contingency + d.unverified;
  setIncidentBadge(attention);
  const acceptedShare = d.total ? Math.round((d.accepted / d.total) * 100) : 0;
  const inProgress = d.pending + d.sent + d.contingency;

  const alert = attention > 0
    ? `<div class="notice warn section-gap"><span class="notice-mark">!</span><div><strong>Hay ${attention} elementos que requieren revisión.</strong> Revise incidencias para localizar trabajos muertos, rechazos, contingencias o documentos no verificados.</div></div>`
    : `<div class="notice ok section-gap"><span class="notice-mark">✓</span><div><strong>Sin incidencias pendientes.</strong> No se observan rechazos, fallos, contingencias ni trabajos muertos en este momento.</div></div>`;

  $('#main').innerHTML = `
    ${alert}
    <section class="kpi-grid section-gap" aria-label="Indicadores principales">
      ${kpi('Documentos', d.total, `<strong>${d.accepted}</strong> aceptados · ${acceptedShare}% del total`, 'info')}
      ${kpi('Aceptados DIAN', d.accepted, majorNote(d.accepted, d.total), 'ok')}
      ${kpi('En proceso', inProgress, `<strong>${d.pending}</strong> pendientes · <strong>${d.sent}</strong> enviados`, 'info')}
      ${kpi('Requieren atención', attention, `<strong>${d.rejected}</strong> rechazados · <strong>${d.failed}</strong> fallos`, attention ? 'bad' : 'ok')}
      ${kpi('Cola de trabajos', j.ready + j.scheduled, `<strong>${j.ready}</strong> listos · <strong>${j.scheduled}</strong> programados`, 'info')}
      ${kpi('Trabajos muertos', j.dead, `${j.stalled ? `<strong>${j.stalled}</strong> con lease vencido` : '<strong>0</strong> con lease vencido'}`, j.dead ? 'bad' : 'ok')}
      ${kpi('Webhooks fallidos', w.dead, `<strong>${w.delivered}</strong> entregados · <strong>${w.queued + w.running}</strong> en curso`, w.dead ? 'bad' : 'ok')}
      ${kpi('Certificados por vencer', c.expiring_30d, `<strong>${c.active}</strong> activos · <strong>${c.expired_active}</strong> vencidos`, c.expiring_30d || c.expired_active ? 'warn' : 'ok')}
    </section>

    <section class="dashboard-grid section-gap">
      <article class="panel">
        <div class="panel-header">
          <div><h2 class="panel-title">Actividad DIAN · últimas 24 horas</h2><p class="panel-subtitle">Eventos registrados por hora</p></div>
          <div class="legend" aria-label="Leyenda">
            <span><i class="accepted"></i>Aceptados</span><span><i class="rejected"></i>Rechazados</span>
            <span><i class="errors"></i>Errores</span><span><i class="sent"></i>Envíos</span>
          </div>
        </div>
        <div class="chart-wrap">${renderChart(data.activity_24h)}</div>
      </article>
      <article class="panel">
        <div class="panel-header"><div><h2 class="panel-title">Actividad reciente</h2><p class="panel-subtitle">Últimos cambios de estado registrados</p></div></div>
        <div class="activity-list">${renderActivity(activity)}</div>
      </article>
    </section>

    <section class="dashboard-grid section-gap">
      <article class="panel">
        <div class="panel-header"><div><h2 class="panel-title">Distribución de documentos</h2><p class="panel-subtitle">Estado actual de todos los comprobantes</p></div></div>
        <div class="panel-body">
          ${distribution([['Aceptados', d.accepted, 'ok'], ['Pendientes', d.pending, 'warn'], ['Enviados a DIAN', d.sent, 'info'], ['Rechazados', d.rejected, 'bad'], ['Fallo local', d.failed, 'bad'], ['Contingencia', d.contingency, 'warn'], ['No verificados', d.unverified, 'violet']], d.total)}
        </div>
      </article>
      <article class="panel">
        <div class="panel-header"><div><h2 class="panel-title">Lectura de salud</h2><p class="panel-subtitle">Resumen del estado observado en PostgreSQL</p></div></div>
        <div class="panel-body">
          <div class="stat-row">
            <span class="stat-chip">Empresas <strong>${data.tenants}</strong></span>
            <span class="stat-chip">Trabajos en ejecución <strong>${j.running}</strong></span>
            <span class="stat-chip">Webhooks en cola <strong>${w.queued}</strong></span>
            <span class="stat-chip">Certificados activos <strong>${c.active}</strong></span>
          </div>
          <div class="notice section-gap"><span class="notice-mark">i</span><div>Esta consola es de <strong>solo lectura</strong>. La disponibilidad de procesos, workers y circuit breakers se consulta en Prometheus y <code>/readyz</code>; este panel muestra el estado persistido de documentos, trabajos y entregas.</div></div>
        </div>
      </article>
    </section>`;
}

function majorNote(accepted, total) {
  return total ? `<strong>${Math.round((accepted / total) * 100)}%</strong> del total registrado` : 'Sin documentos registrados';
}

function renderChart(buckets) {
  if (!buckets?.length) return '<div class="empty">Sin datos de actividad.</div>';
  const max = Math.max(1, ...buckets.flatMap((bucket) => [bucket.accepted, bucket.rejected, bucket.errors, bucket.sent]));
  const bar = (value, kind) => `<span class="bar ${kind}" style="height:${value ? Math.max(3, (value / max) * 100) : 0}%"></span>`;
  const columns = buckets.map((bucket) => {
    const label = formatTime(bucket.bucket).slice(0, 5);
    return `<div class="bar-group" title="${esc(label)} · Aceptados ${bucket.accepted} · Rechazados ${bucket.rejected} · Errores ${bucket.errors} · Envíos ${bucket.sent}">
      ${bar(bucket.accepted, 'accepted')}${bar(bucket.rejected, 'rejected')}${bar(bucket.errors, 'errors')}${bar(bucket.sent, 'sent')}
    </div>`;
  }).join('');
  return `<div class="chart" role="img" aria-label="Gráfico de eventos DIAN por hora en las últimas 24 horas">${columns}</div>
    <div class="chart-axis"><span>${esc(formatTime(buckets[0].bucket).slice(0, 5))}</span><span>Hace 12 h</span><span>Ahora</span></div>`;
}

function renderActivity(items) {
  if (!items?.length) return '<div class="empty">Aún no hay eventos DIAN registrados.</div>';
  return items.map((item) => {
    const [label, tone] = STATUS[item.event_status] || [item.event_status, 'neutral'];
    return `<div class="activity-item">
      <span class="activity-dot ${tone}" aria-hidden="true"></span>
      <div class="activity-main">
        <strong>${esc(docLabel(item))} · ${esc(EVENT_LABEL[item.event_status] || label)}</strong>
        <small>${esc(item.tenant_name)}${item.dian_response_code ? ` · Código ${esc(item.dian_response_code)}` : ''}${item.dian_response_message ? ` · ${esc(item.dian_response_message)}` : ''}</small>
        <button class="button-link tiny" type="button" data-open-doc="${esc(item.document_id)}">Abrir documento</button>
      </div>
      <time class="activity-time" datetime="${esc(item.created_at)}">${esc(formatTime(item.created_at))}</time>
    </div>`;
  }).join('');
}

function distribution(rows, total) {
  if (!total) return '<div class="empty">Sin documentos registrados.</div>';
  return rows.filter(([, value]) => value > 0).map(([label, value, tone]) => {
    const percent = Math.round((value / total) * 100);
    return `<div class="section-gap">
      <div style="display:flex;justify-content:space-between;gap:.5rem;font-size:.74rem"><span>${esc(label)}</span><span class="muted"><strong style="color:var(--ink)">${value}</strong> · ${percent}%</span></div>
      <div class="meter ${tone === 'bad' ? 'bad' : tone === 'warn' ? 'warn' : ''}"><span style="width:${percent}%"></span></div>
    </div>`;
  }).join('');
}

async function loadOverview({ silent = false } = {}) {
  if (state.busy) return;
  state.busy = true;
  if (!silent) setLoading();
  try {
    const [overview, activity] = await Promise.all([
      api('/api/overview'), api('/api/activity?limit=10'),
    ]);
    if (state.view !== 'overview') return;
    renderOverview(overview, activity);
    markUpdated();
  } catch (error) {
    if (!(error instanceof UnauthorizedError) && !silent) showError(error);
  } finally {
    state.busy = false;
  }
}

function tenantOptions(selected) {
  return `<option value="">Todas las empresas</option>${state.tenants.map((tenant) =>
    `<option value="${esc(tenant.id)}" ${selected === tenant.id ? 'selected' : ''}>${esc(tenant.registration_name)}</option>`).join('')}`;
}

async function ensureTenants() {
  if (!state.tenantsLoaded) {
    state.tenants = await api('/api/tenants');
    state.tenantsLoaded = true;
  }
}

async function loadDocuments({ silent = false } = {}) {
  if (!silent) setLoading();
  await ensureTenants();
  const params = new URLSearchParams();
  params.set('limit', String(state.documents.limit));
  params.set('offset', String(state.documents.offset));
  for (const [key, value] of Object.entries(state.filters)) {
    if (value) params.set(key, value);
  }
  const data = await api(`/api/documents?${params.toString()}`);
  state.documents = data;
  if (state.view !== 'documents') return;
  renderDocuments(data);
  markUpdated();
}

function renderDocuments(data) {
  const f = state.filters;
  const statusOptions = ['dian_accepted', 'pending', 'sent_dian', 'dian_rejected', 'processing_failed', 'contingency_pending', 'contingency_sent', 'received_unverified', 'draft'];
  const rows = data.items.length ? data.items.map((doc) => `
    <tr class="clickable" data-open-doc="${esc(doc.id)}">
      <td><span class="doc-id">${esc(docLabel(doc))}</span><span class="cell-sub">${esc(shortId(doc.id))}</span></td>
      <td><span class="cell-main">${esc(doc.tenant_name)}</span><span class="cell-sub mono">${esc(doc.tenant_tax_id)}</span></td>
      <td>${esc(DOCUMENT_TYPE[doc.document_type] || doc.document_type)}<span class="cell-sub">${esc(DIRECTION[doc.direction] || doc.direction)}</span></td>
      <td>${statusBadge(doc.status)}</td>
      <td class="nowrap">${esc(formatDate(doc.created_at))}</td>
      <td><code title="${esc(doc.cufe_cude)}">${esc((doc.cufe_cude || '').slice(0, 16))}${doc.cufe_cude?.length > 16 ? '…' : ''}</code>${doc.has_signed_xml ? '<span class="cell-sub">XML firmado disponible</span>' : ''}</td>
      <td><button class="button-link" type="button" data-open-doc="${esc(doc.id)}">Abrir</button></td>
    </tr>`).join('') : `<tr><td colspan="7"><div class="empty">No hay documentos que coincidan con los filtros.</div></td></tr>`;
  const from = data.total ? data.offset + 1 : 0;
  const to = Math.min(data.offset + data.items.length, data.total);
  $('#main').innerHTML = `
    <section class="panel">
      <form id="doc-filters" class="toolbar">
        <div class="field field-search"><label for="doc-q">Buscar</label>
          <input id="doc-q" name="q" class="field-input" value="${esc(f.q)}" placeholder="Prefijo, número, CUFE, NIT o empresa" maxlength="120">
        </div>
        <div class="field field-select"><label for="doc-tenant">Empresa</label>
          <select id="doc-tenant" name="tenant_id" class="field-input">${tenantOptions(f.tenant_id)}</select>
        </div>
        <div class="field field-select"><label for="doc-status">Estado</label>
          <select id="doc-status" name="status" class="field-input"><option value="">Todos</option>${statusOptions.map((status) =>
            `<option value="${esc(status)}" ${f.status === status ? 'selected' : ''}>${esc(STATUS[status]?.[0] || status)}</option>`).join('')}</select>
        </div>
        <div class="field field-select"><label for="doc-direction">Dirección</label>
          <select id="doc-direction" name="direction" class="field-input"><option value="">Todas</option><option value="outbound" ${f.direction === 'outbound' ? 'selected' : ''}>Emitidos</option><option value="inbound" ${f.direction === 'inbound' ? 'selected' : ''}>Recibidos</option></select>
        </div>
        <div class="field-action"><button class="button button-primary" type="submit">Aplicar filtros</button><button class="button" type="button" id="doc-clear">Limpiar</button></div>
      </form>
      <div class="table-wrap">
        <table aria-label="Documentos electrónicos">
          <thead><tr><th>Documento</th><th>Empresa</th><th>Tipo</th><th>Estado</th><th>Creado</th><th>CUFE / CUDE</th><th></th></tr></thead>
          <tbody>${rows}</tbody>
        </table>
      </div>
      <div class="pager"><span>Mostrando ${from}–${to} de ${data.total} documentos</span>
        <div class="pager-actions"><button class="button button-small" type="button" data-page="prev" ${data.offset <= 0 ? 'disabled' : ''}>Anterior</button><button class="button button-small" type="button" data-page="next" ${to >= data.total ? 'disabled' : ''}>Siguiente</button></div>
      </div>
      <p class="tiny-note">Vista de solo lectura. Los secretos del payload (<code>software_pin</code>, <code>technical_key</code>) nunca se devuelven a la consola.</p>
    </section>`;
}

async function loadIncidents() {
  setLoading('Revisando incidencias…');
  const data = await api('/api/incidents');
  if (state.view !== 'incidents') return;
  const count = data.dead_jobs.length + data.stalled_jobs.length + data.dead_deliveries.length;
  setIncidentBadge(count);
  const noIncidents = count === 0 && data.attention_documents.length === 0;
  const jobRows = (rows) => rows.length ? rows.map((job) => `<tr>
      <td><button class="button-link" type="button" data-open-doc="${esc(job.document_id)}">${esc(shortId(job.document_id))}</button><span class="cell-sub">${esc(job.tenant_name)} · ${esc(job.kind)}</span></td>
      <td>${statusBadge(job.status)}<span class="cell-sub">${job.attempts}/${job.max_attempts} intentos</span></td>
      <td class="break">${esc(job.last_error || '—')}</td>
      <td class="nowrap">${esc(formatDate(job.updated_at))}${job.locked_until ? `<span class="cell-sub">lease ${esc(formatDate(job.locked_until))}</span>` : ''}</td>
    </tr>`).join('') : '<tr><td colspan="4"><div class="empty">Sin registros.</div></td></tr>';
  const deliveryRows = data.dead_deliveries.length ? data.dead_deliveries.map((delivery) => `<tr>
      <td><span class="cell-main">${esc(delivery.tenant_name)}</span><span class="cell-sub break">${esc(delivery.target_url)}</span></td>
      <td><button class="button-link" type="button" data-open-doc="${esc(delivery.document_id)}">${esc(shortId(delivery.document_id))}</button><span class="cell-sub">${esc(delivery.event_type)}</span></td>
      <td>${statusBadge(delivery.status)}<span class="cell-sub">${delivery.attempts}/${delivery.max_attempts} intentos${delivery.last_status_code ? ` · HTTP ${delivery.last_status_code}` : ''}</span></td>
      <td class="break">${esc(delivery.last_error || '—')}</td>
      <td class="nowrap">${esc(formatDate(delivery.updated_at))}</td>
    </tr>`).join('') : '<tr><td colspan="5"><div class="empty">Sin entregas muertas.</div></td></tr>';
  const docRows = data.attention_documents.length ? data.attention_documents.map((doc) => `<tr>
      <td><button class="button-link" type="button" data-open-doc="${esc(doc.id)}">${esc(docLabel(doc))}</button></td>
      <td>${esc(doc.tenant_name)}</td><td>${esc(DOCUMENT_TYPE[doc.document_type] || doc.document_type)}</td>
      <td>${statusBadge(doc.status)}</td><td class="nowrap">${esc(formatDate(doc.created_at))}</td>
    </tr>`).join('') : '<tr><td colspan="5"><div class="empty">Sin documentos en estados de atención.</div></td></tr>';
  $('#main').innerHTML = `
    ${noIncidents ? '<div class="notice ok"><span class="notice-mark">✓</span><div><strong>No hay incidencias pendientes.</strong> No se observan trabajos muertos, leases vencidos ni entregas fallidas.</div></div>' : ''}
    <div class="notice section-gap"><span class="notice-mark">i</span><div>Esta vista es de <strong>solo lectura</strong>. Los reintentos se realizan mediante la API administrativa existente, nunca desde este panel en su primera versión.</div></div>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Trabajos muertos</h2><p class="panel-subtitle">${data.dead_jobs.length} registros · máximo 100</p></div></div><div class="table-wrap"><table><thead><tr><th>Documento</th><th>Estado</th><th>Último error</th><th>Actualizado</th></tr></thead><tbody>${jobRows(data.dead_jobs)}</tbody></table></div></section>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Leases vencidos</h2><p class="panel-subtitle">Trabajos en ejecución cuyo lease ya expiró · ${data.stalled_jobs.length}</p></div></div><div class="table-wrap"><table><thead><tr><th>Documento</th><th>Estado</th><th>Último error</th><th>Actualizado</th></tr></thead><tbody>${jobRows(data.stalled_jobs)}</tbody></table></div></section>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Entregas de webhook muertas</h2><p class="panel-subtitle">${data.dead_deliveries.length} registros · máximo 100</p></div></div><div class="table-wrap"><table><thead><tr><th>Destino</th><th>Documento</th><th>Estado</th><th>Último error</th><th>Actualizado</th></tr></thead><tbody>${deliveryRows}</tbody></table></div></section>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Documentos que requieren atención</h2><p class="panel-subtitle">Rechazados, fallos locales, contingencia o no verificados · ${data.attention_documents.length}</p></div></div><div class="table-wrap"><table><thead><tr><th>Documento</th><th>Empresa</th><th>Tipo</th><th>Estado</th><th>Creado</th></tr></thead><tbody>${docRows}</tbody></table></div></section>`;
  markUpdated();
}

function certPresentation(tenant) {
  if (!tenant.certificate_id || !tenant.expiration_date) return ['Sin certificado activo', 'neutral', ''];
  const expiration = new Date(tenant.expiration_date);
  const days = Math.ceil((expiration.getTime() - Date.now()) / 86400000);
  if (Number.isNaN(days)) return ['Fecha inválida', 'neutral', ''];
  if (days < 0) return [`Vencido hace ${Math.abs(days)} días`, 'bad', `${days}`];
  if (days <= 30) return [`Vence en ${days} días`, 'warn', `${days}`];
  return [`Vigente · ${days} días`, 'ok', `${days}`];
}

async function loadTenants() {
  setLoading('Cargando empresas y certificados…');
  const [tenants, ranges] = await Promise.all([api('/api/tenants'), api('/api/numbering-ranges')]);
  state.tenants = tenants;
  state.tenantsLoaded = true;
  if (state.view !== 'tenants') return;
  const cards = tenants.length ? tenants.map((tenant) => {
    const [certText, certTone] = certPresentation(tenant);
    return `<article class="tenant-card">
      <div class="tenant-card-top"><div><h3 class="tenant-name">${esc(tenant.registration_name)}</h3><p class="tenant-tax">NIT ${esc(tenant.tax_id)} · ${esc(tenant.tax_regime || 'régimen sin indicar')}</p></div>${statusBadge('active')}</div>
      <div class="tenant-facts">
        <div class="fact"><small>Documentos</small><strong>${tenant.document_count}</strong></div>
        <div class="fact"><small>API keys activas</small><strong>${tenant.active_api_keys}</strong></div>
        <div class="fact"><small>Último documento</small><strong>${esc(formatDate(tenant.last_document_at))}</strong></div>
      </div>
      <div class="cert-line"><div><strong>Certificado</strong><br><span class="badge ${certTone}">${esc(certText)}</span><br><span class="mono break">${esc(tenant.vault_reference_path || 'sin referencia')}</span>${tenant.thumbprint ? `<br><span class="tiny break">Huella ${esc(tenant.thumbprint)}</span>` : ''}</div></div>
      <p class="tiny muted" style="margin:.6rem 0 0">Recepción: ${esc(tenant.reception_email || '—')}</p>
    </article>`;
  }).join('') : '<div class="empty">No hay empresas registradas.</div>';
  const rangeRows = ranges.length ? ranges.map((range) => {
    const total = Math.max(1, range.to_number - range.from_number + 1);
    const used = Math.max(0, range.current_counter - range.from_number + 1);
    const percent = Math.min(100, Math.round((used / total) * 100));
    const expired = new Date(range.valid_date_to).getTime() < Date.now();
    const meterTone = expired || percent >= 95 ? 'bad' : percent >= 80 ? 'warn' : '';
    return `<tr>
      <td><span class="cell-main">${esc(range.tenant_name)}</span><span class="cell-sub">${esc(DOCUMENT_TYPE[range.document_type] || range.document_type)} · <code>${esc(range.prefix)}</code></span></td>
      <td><strong>${range.current_counter}</strong><span class="muted"> / ${range.to_number}</span><span class="cell-sub">desde ${range.from_number} · quedan ${range.remaining}</span><div class="meter ${meterTone}"><span style="width:${percent}%"></span></div></td>
      <td>${statusBadge(expired ? 'dian_rejected' : 'active').replace('Rechazado', 'Vencido')}<span class="cell-sub">${esc(formatDate(range.valid_date_to))}</span></td>
    </tr>`;
  }).join('') : '<tr><td colspan="3"><div class="empty">Sin rangos de numeración.</div></td></tr>';
  $('#main').innerHTML = `
    <div class="notice"><span class="notice-mark">◇</span><div>Los certificados se muestran mediante su referencia y metadatos. <strong>Las claves privadas y tokens del proveedor nunca pasan por esta consola.</strong></div></div>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Empresas</h2><p class="panel-subtitle">${tenants.length} tenants registrados</p></div></div><div class="tenant-grid">${cards}</div></section>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Rangos de numeración</h2><p class="panel-subtitle">Consumo actual por empresa, prefijo y tipo</p></div></div><div class="table-wrap"><table><thead><tr><th>Empresa / rango</th><th>Consumo</th><th>Vigencia</th></tr></thead><tbody>${rangeRows}</tbody></table></div></section>`;
  markUpdated();
}

async function loadWebhooks() {
  setLoading('Cargando webhooks…');
  const data = await api('/api/webhooks');
  if (state.view !== 'webhooks') return;
  const subscriptions = data.subscriptions.length ? data.subscriptions.map((hook) => `<tr>
      <td><span class="cell-main">${esc(hook.tenant_name)}</span><span class="cell-sub break">${esc(hook.target_url)}</span></td>
      <td>${statusBadge(hook.status)}<span class="cell-sub">${esc(hook.event_type)}</span></td>
      <td>${hook.total_deliveries}<span class="cell-sub">${hook.dead_deliveries ? `${hook.dead_deliveries} muertas` : 'sin muertes'}</span></td>
    </tr>`).join('') : '<tr><td colspan="3"><div class="empty">Sin suscripciones de webhook.</div></td></tr>';
  const deliveries = data.deliveries.length ? data.deliveries.map((delivery) => `<tr>
      <td><span class="cell-main">${esc(delivery.tenant_name)}</span><span class="cell-sub break">${esc(delivery.target_url)}</span></td>
      <td><button class="button-link" type="button" data-open-doc="${esc(delivery.document_id)}">${esc(shortId(delivery.document_id))}</button><span class="cell-sub">${esc(delivery.event_type)}</span></td>
      <td>${statusBadge(delivery.status)}<span class="cell-sub">${delivery.attempts}/${delivery.max_attempts} intentos${delivery.last_status_code ? ` · HTTP ${delivery.last_status_code}` : ''}</span></td>
      <td class="break">${esc(delivery.last_error || '—')}</td><td class="nowrap">${esc(formatDate(delivery.updated_at))}</td>
    </tr>`).join('') : '<tr><td colspan="5"><div class="empty">Sin entregas registradas.</div></td></tr>';
  $('#main').innerHTML = `
    <div class="notice"><span class="notice-mark">↗</span><div>Los secretos de firma de webhooks no se almacenan en esta vista ni se devuelven por la API de consola.</div></div>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Suscripciones</h2><p class="panel-subtitle">${data.subscriptions.length} suscripciones · máximo 200</p></div></div><div class="table-wrap"><table><thead><tr><th>Tenant / destino</th><th>Estado y evento</th><th>Entregas</th></tr></thead><tbody>${subscriptions}</tbody></table></div></section>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Entregas recientes</h2><p class="panel-subtitle">Últimas ${data.deliveries.length} entregas registradas</p></div></div><div class="table-wrap"><table><thead><tr><th>Destino</th><th>Documento</th><th>Estado</th><th>Último error</th><th>Actualizado</th></tr></thead><tbody>${deliveries}</tbody></table></div></section>`;
  markUpdated();
}

async function loadAudit() {
  setLoading('Cargando bitácora administrativa…');
  const entries = await api('/api/audit?limit=100');
  if (state.view !== 'audit') return;
  const rows = entries.length ? entries.map((entry) => `<tr>
      <td class="nowrap">${esc(formatDate(entry.created_at))}</td>
      <td><span class="cell-main">${esc(entry.action)}</span><span class="cell-sub mono">${esc(shortId(entry.id))}</span></td>
      <td>${esc(entry.tenant_name || '—')}${entry.tenant_id ? `<span class="cell-sub mono">${esc(shortId(entry.tenant_id))}</span>` : ''}</td>
      <td class="mono">${esc(entry.subject_id ? shortId(entry.subject_id) : '—')}</td>
      <td class="json-cell"><details><summary>Ver detalles</summary>${jsonBlock(entry.details)}</details></td>
    </tr>`).join('') : '<tr><td colspan="5"><div class="empty">Sin registros de auditoría administrativa.</div></td></tr>';
  $('#main').innerHTML = `
    <div class="notice"><span class="notice-mark">⌑</span><div>Bitácora persistida por la administración de Dian-Service. La consola <strong>no</strong> registra accesos ni modificaciones porque es de solo lectura.</div></div>
    <section class="panel section-gap"><div class="panel-header"><div><h2 class="panel-title">Auditoría administrativa</h2><p class="panel-subtitle">Últimas ${entries.length} acciones · máximo 200</p></div></div><div class="table-wrap"><table><thead><tr><th>Fecha</th><th>Acción</th><th>Empresa</th><th>Recurso</th><th>Detalles</th></tr></thead><tbody>${rows}</tbody></table></div></section>`;
  markUpdated();
}

async function loadView({ silent = false } = {}) {
  stopAutoRefresh();
  const meta = VIEW_META[state.view] || VIEW_META.overview;
  $('#page-title').textContent = meta[0];
  $('#page-subtitle').textContent = meta[1];
  $$('.nav-item').forEach((button) => button.classList.toggle('active', button.dataset.view === state.view));
  if (state.view !== 'overview') setLive('Actualización manual', true);
  if (!silent) setLoading();
  try {
    if (state.view === 'overview') {
      await loadOverview({ silent });
      startAutoRefresh();
    } else if (state.view === 'documents') {
      await loadDocuments({ silent });
    } else if (state.view === 'incidents') {
      await loadIncidents();
    } else if (state.view === 'tenants') {
      await loadTenants();
    } else if (state.view === 'webhooks') {
      await loadWebhooks();
    } else if (state.view === 'audit') {
      await loadAudit();
    }
  } catch (error) {
    if (!(error instanceof UnauthorizedError)) showError(error);
  }
}

async function openDocument(id) {
  const drawer = $('#drawer');
  const overlay = $('#drawer-overlay');
  drawer.hidden = false;
  overlay.hidden = false;
  drawer.setAttribute('aria-hidden', 'false');
  document.body.style.overflow = 'hidden';
  $('#drawer-title').textContent = `Documento ${shortId(id)}`;
  $('#drawer-body').innerHTML = '<section class="loading-panel"><span class="spinner" aria-hidden="true"></span><span>Cargando trazabilidad…</span></section>';
  try {
    const detail = await api(`/api/documents/${encodeURIComponent(id)}`);
    renderDetail(detail);
  } catch (error) {
    if (error instanceof UnauthorizedError) return;
    $('#drawer-body').innerHTML = `<div class="error-panel" role="alert"><strong>No se pudo cargar el documento</strong>${esc(error.message)}</div>`;
  }
}

function closeDrawer() {
  const drawer = $('#drawer');
  drawer.hidden = true;
  $('#drawer-overlay').hidden = true;
  drawer.setAttribute('aria-hidden', 'true');
  document.body.style.overflow = '';
}

function renderDetail(detail) {
  const doc = detail.document;
  $('#drawer-title').textContent = `${docLabel(doc)} · ${doc.tenant_name}`;
  const events = detail.events.length ? detail.events.map((event) => {
    const [label, tone] = STATUS[event.event_status] || [event.event_status, 'neutral'];
    return `<div class="timeline-item">
      <span class="timeline-mark ${tone}" aria-hidden="true"></span>
      <div class="timeline-main">
        <div class="timeline-title">${statusBadge(event.event_status)} <span>${esc(EVENT_LABEL[event.event_status] || label)}</span>${event.dian_response_code ? `<code>${esc(event.dian_response_code)}</code>` : ''}</div>
        <div class="timeline-time">${esc(formatDate(event.created_at))}</div>
        ${event.dian_response_message ? `<div class="timeline-desc">${esc(event.dian_response_message)}</div>` : ''}
        ${event.soap_trace_id ? `<div class="timeline-desc"><span class="faint">trace</span> <code>${esc(event.soap_trace_id)}</code></div>` : ''}
      </div>
    </div>`;
  }).join('') : '<div class="empty">Sin eventos DIAN registrados.</div>';
  const jobs = detail.jobs.length ? detail.jobs.map((job) => `<tr>
      <td><span class="cell-main">${esc(job.kind)}</span><span class="cell-sub">${esc(shortId(job.id))}</span></td>
      <td>${statusBadge(job.status)}<span class="cell-sub">${job.attempts}/${job.max_attempts}</span></td>
      <td class="break">${esc(job.last_error || '—')}</td>
      <td class="nowrap">${esc(formatDate(job.updated_at))}</td>
    </tr>`).join('') : '<tr><td colspan="4"><div class="empty">Sin trabajos asociados.</div></td></tr>';
  const deliveries = detail.deliveries.length ? detail.deliveries.map((delivery) => `<tr>
      <td><span class="cell-sub break">${esc(delivery.target_url)}</span></td>
      <td>${statusBadge(delivery.status)}<span class="cell-sub">${delivery.attempts}/${delivery.max_attempts} intentos</span></td>
      <td class="break">${esc(delivery.last_error || '—')}</td>
      <td class="nowrap">${esc(formatDate(delivery.updated_at))}</td>
    </tr>`).join('') : '<tr><td colspan="4"><div class="empty">Sin entregas de webhook asociadas.</div></td></tr>';
  const downloads = [
    doc.has_original_xml ? `<button class="button button-small" type="button" data-download="${esc(doc.id)}" data-kind="original">Descargar XML original</button>` : '',
    doc.has_signed_xml ? `<button class="button button-small" type="button" data-download="${esc(doc.id)}" data-kind="signed">Descargar XML firmado</button>` : '',
  ].join('');
  $('#drawer-body').innerHTML = `
    <div class="drawer-actions">${statusBadge(doc.status)} ${downloads}</div>
    <div class="detail-grid section-gap">
      ${detailFact('Empresa', doc.tenant_name)}
      ${detailFact('NIT', doc.tenant_tax_id, true)}
      ${detailFact('Tipo / dirección', `${DOCUMENT_TYPE[doc.document_type] || doc.document_type} · ${DIRECTION[doc.direction] || doc.direction}`)}
      ${detailFact('Fecha de creación', formatDate(doc.created_at))}
      ${detailFact('Emisor', doc.issuer_nit || '—', true)}
      ${detailFact('Identificador', shortId(doc.id), true)}
    </div>
    <div class="detail-fact"><small>CUFE / CUDE</small><code class="break">${esc(doc.cufe_cude || '—')}</code></div>
    <section class="detail-section"><h3>Línea de tiempo DIAN</h3><div class="panel panel-body"><div class="timeline">${events}</div></div></section>
    <section class="detail-section"><h3>Trabajos de la cola</h3><div class="panel"><div class="table-wrap"><table><thead><tr><th>Trabajo</th><th>Estado</th><th>Último error</th><th>Actualizado</th></tr></thead><tbody>${jobs}</tbody></table></div></div></section>
    <section class="detail-section"><h3>Entregas de webhook</h3><div class="panel"><div class="table-wrap"><table><thead><tr><th>Destino</th><th>Estado</th><th>Último error</th><th>Actualizado</th></tr></thead><tbody>${deliveries}</tbody></table></div></div></section>
    <section class="detail-section"><h3>Payload persistido</h3><details><summary>Ver JSON (secretos redactados)</summary>${jsonBlock(doc.payload)}</details></section>`;
}

async function downloadXml(documentId, kind) {
  try {
    const response = await fetch(`/api/documents/${encodeURIComponent(documentId)}/xml/${encodeURIComponent(kind)}`, {
      headers: { Authorization: `Bearer ${state.token}` }, cache: 'no-store',
    });
    if (response.status === 401) {
      handleUnauthorized();
      return;
    }
    if (!response.ok) {
      let payload = null;
      try { payload = await response.json(); } catch { /* respuesta no JSON */ }
      throw new Error(payload?.error?.message || `Error HTTP ${response.status}`);
    }
    const blob = await response.blob();
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = `document-${documentId}-${kind}.xml`;
    document.body.appendChild(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);
  } catch (error) {
    showToast(error.message || 'No se pudo descargar el XML');
  }
}

async function enterSession(token) {
  state.token = token;
  sessionStorage.setItem(TOKEN_KEY, token);
  const meta = await api('/api/meta');
  $('#console-version').textContent = `Dian-Service v${meta.version} · solo lectura`;
  showApp();
  const fromHash = location.hash.replace('#', '');
  state.view = VIEW_META[fromHash] ? fromHash : 'overview';
  await loadView();
}

$('#login-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const token = $('#token-input').value.trim();
  if (!token) return;
  $('#login-error').hidden = true;
  try {
    await enterSession(token);
  } catch (error) {
    if (error instanceof UnauthorizedError) return;
    state.token = '';
    sessionStorage.removeItem(TOKEN_KEY);
    const message = $('#login-error');
    message.textContent = error.message || 'No se pudo iniciar la consola';
    message.hidden = false;
  }
});

$('#logout-button').addEventListener('click', () => {
  state.token = '';
  sessionStorage.removeItem(TOKEN_KEY);
  closeDrawer();
  showLogin();
});

$('#refresh-button').addEventListener('click', () => { void loadView({ silent: true }); });
$('#drawer-close').addEventListener('click', closeDrawer);
$('#drawer-overlay').addEventListener('click', closeDrawer);

$$('.nav-item').forEach((button) => {
  button.addEventListener('click', () => {
    if (!VIEW_META[button.dataset.view]) return;
    state.view = button.dataset.view;
    history.replaceState(null, '', `#${state.view}`);
    void loadView();
  });
});

document.addEventListener('click', (event) => {
  const opener = event.target.closest('[data-open-doc]');
  if (opener) {
    event.preventDefault();
    event.stopPropagation();
    if (opener.tagName !== 'TR') {
      void openDocument(opener.dataset.openDoc);
      return;
    }
  }
  const row = event.target.closest('tr[data-open-doc]');
  if (row) {
    void openDocument(row.dataset.openDoc);
    return;
  }
  const page = event.target.closest('[data-page]');
  if (page) {
    const delta = page.dataset.page === 'next' ? state.documents.limit : -state.documents.limit;
    state.documents.offset = Math.max(0, state.documents.offset + delta);
    void loadView({ silent: false }).catch(showError);
    return;
  }
  const download = event.target.closest('[data-download]');
  if (download) {
    void downloadXml(download.dataset.download, download.dataset.kind);
  }
});

document.addEventListener('submit', (event) => {
  if (event.target.id !== 'doc-filters') return;
  event.preventDefault();
  const form = new FormData(event.target);
  state.filters = {
    q: String(form.get('q') || '').trim(),
    tenant_id: String(form.get('tenant_id') || ''),
    status: String(form.get('status') || ''),
    direction: String(form.get('direction') || ''),
  };
  state.documents.offset = 0;
  void loadDocuments().catch(showError);
});

document.addEventListener('click', (event) => {
  if (event.target.id !== 'doc-clear') return;
  state.filters = { q: '', tenant_id: '', status: '', direction: '' };
  state.documents.offset = 0;
  void loadDocuments().catch(showError);
});

document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !$('#drawer').hidden) closeDrawer();
});

document.addEventListener('DOMContentLoaded', () => {
  if (state.token) {
    void enterSession(state.token).catch(() => showLogin());
  } else {
    showLogin();
  }
});

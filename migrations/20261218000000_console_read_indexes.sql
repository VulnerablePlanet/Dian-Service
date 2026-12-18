-- 20261218000000_console_read_indexes.sql
-- Índices para la consola opcional de solo lectura. No cambian el comportamiento del dominio;
-- evitan recorridos completos al ordenar documentos, actividad, trabajos, entregas y auditoría.
CREATE INDEX IF NOT EXISTS idx_documents_console_created
    ON documents (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_dian_events_console_created
    ON dian_events (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_jobs_console_updated
    ON jobs (updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_webhook_deliveries_console_updated
    ON webhook_deliveries (updated_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_admin_audit_log_console_created
    ON admin_audit_log (created_at DESC, id DESC);

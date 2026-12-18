# Dian Console: auditoría local de solo lectura

`dian-console` es una consola web opcional para inspeccionar un despliegue de Dian-Service que utiliza `api-server`, `worker` y PostgreSQL. No es un crate de la capa de dominio ni una dependencia obligatoria: un consumidor que usa `crypto-signer` o `ubl-engine` dentro de su propio ERP no necesita instalar ni ejecutar esta consola.

La primera versión es deliberadamente **de solo lectura**. Permite revisar documentos, eventos, trabajos, webhooks, empresas, certificados, rangos y la bitácora administrativa. No reintenta trabajos, no emite documentos, no rota certificados y no escribe en PostgreSQL.

## Inicio rápido

Desde la raíz del workspace, con el mismo `DATABASE_URL` que usan `api-server` y `worker`:

```bash
cargo run --bin dian-console -- --open
```

La terminal muestra algo similar a:

```text
Dian Console - auditoria de solo lectura
URL:   http://127.0.0.1:8090
Token efimero (solo se muestra una vez): 3f0...
Acceso restringido a loopback. Pegue el token en la pantalla de acceso.
```

1. Deje el proceso en ejecución.
2. Abra la URL en el navegador. `--open` intenta abrirla automáticamente en Windows, macOS o Linux con `xdg-open`.
3. Pegue el token en la pantalla de acceso. El navegador lo conserva solo en `sessionStorage`; no se escribe en disco.
4. Para detener la consola, pulse `Ctrl+C` en la terminal.

En una build de release, el binario queda en `target/release/dian-console` (o `dian-console.exe` en Windows):

```bash
cargo build --release --bin dian-console
./target/release/dian-console --open
```

### Opciones

```text
--listen, -l <IP:puerto>   Escucha en esa dirección. Por defecto 127.0.0.1:8090.
--open, -o                 Intenta abrir el navegador predeterminado.
--help, -h                 Muestra la ayuda.
```

También se puede fijar `DIAN_CONSOLE_ADDR`.

## Token y exposición de red

- En loopback, si `DIAN_CONSOLE_TOKEN` no está definida, la consola genera un token aleatorio de 256 bits y lo imprime una sola vez. Cambia en cada inicio.
- Si se define `DIAN_CONSOLE_TOKEN`, debe tener al menos 24 caracteres. Esto permite mantener una sesión entre reinicios.
- La opción `--listen 0.0.0.0:8090` **exige** `DIAN_CONSOLE_TOKEN`. Aun así, el servidor habla HTTP: para acceso fuera de la máquina debe colocarse detrás de un proxy reverso con TLS y controles de acceso. No se recomienda escuchar en una interfaz pública directamente.
- El token se compara mediante hash SHA-256 y comparación en tiempo constante. No se registra en las trazas.
- El CSP, `X-Frame-Options: DENY`, `nosniff` y `Cache-Control: no-store` se envían en las respuestas.

## Rol PostgreSQL de solo lectura

La consola solo emite `SELECT`, pero la garantía más fuerte es usar un rol dedicado sin permisos de escritura. Un ejemplo para adaptar al nombre de la base y a su política de credenciales:

```sql
CREATE ROLE dian_console LOGIN PASSWORD 'una-clave-larga';
GRANT CONNECT ON DATABASE dian TO dian_console;
GRANT USAGE ON SCHEMA public TO dian_console;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO dian_console;
ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT ON TABLES TO dian_console;
```

La consola no ejecuta migraciones ni crea índices. Las migraciones del proyecto, incluida `20261218000000_console_read_indexes.sql` para las consultas de lectura, deben aplicarlas los procesos de operación normales. En tablas grandes, programe la creación de esos índices en una ventana de mantenimiento.

## Qué muestra

| Vista | Contenido |
|---|---|
| Resumen | Documentos por estado, trabajos listos/en ejecución/muertos, entregas de webhooks, certificados activos o por vencer y actividad de las últimas 24 horas. Se actualiza cada 5 segundos mientras está abierta. |
| Documentos | Búsqueda y filtros por empresa, estado y dirección; paginación; detalle con línea de tiempo DIAN, trabajos, entregas de webhook y payload persistido con secretos redactados. |
| Incidencias | Trabajos muertos, leases vencidos, entregas de webhook muertas y documentos rechazados, fallidos, en contingencia o no verificados. |
| Empresas | Datos del tenant, cantidad de documentos, API keys activas, último documento, certificado activo (referencia y vencimiento) y rangos de numeración con su consumo. |
| Webhooks | Suscripciones, destino, evento y conteo de entregas; últimas entregas y su error más reciente. No devuelve secretos de firma. |
| Auditoría | Últimos registros de `admin_audit_log`, con acción, tenant, recurso y detalles. |

El payload del documento se redacta antes de salir del servidor: se eliminan `software_pin` y `technical_key`. La lista de documentos no devuelve XML ni payload completos. Los XML original y firmado solo se descargan bajo petición autenticada desde el detalle, con nombre de archivo generado por la consola.

## Lo que esta primera versión no hace

- No reintenta trabajos ni entregas muertas.
- No crea ni revoca API keys, no modifica empresas, certificados ni rangos.
- No permite introducir tokens de Vault ni claves privadas. La referencia del certificado y sus metadatos se muestran, pero las credenciales del proveedor siguen en el gestor de secretos del despliegue.
- No sustituye Prometheus, Grafana, Loki o el sistema de trazas. Las métricas de circuit breakers y de workers en vuelo viven en cada proceso; para series históricas y agregación entre réplicas debe usarse Prometheus.
- No incluye usuarios, roles ni OIDC. El token de consola es un control de acceso único para un operador; para uso multioperador se recomienda ponerla detrás de un proxy autenticado mientras se incorpora RBAC.
- No registra accesos de lectura; solo muestra la bitácora administrativa ya existente.

## Arquitectura

La consola es un crate independiente (`console`), con su propio binario y una SPA embebida con `include_str!`. Se conecta directamente al PostgreSQL del despliegue con un pool máximo de cuatro conexiones. No depende de que `api-server` o `worker` estén accesibles por red y puede ejecutarse en la misma máquina o en otra con acceso a la base.

```text
Navegador
   │ HTTP(S) + token Bearer
   ▼
dian-console (solo lectura)
   │ SELECT
   ▼
PostgreSQL de Dian-Service
```

La consola no se enlaza con los crates de dominio, UBL ni firma. Por eso no aumenta las dependencias de los consumidores que usan Dian-Service como librería.

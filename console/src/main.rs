use dian_console::auth::{generate_token, hash_token, is_loopback, ConsoleState};
use dian_console::router;
use sqlx::postgres::PgPoolOptions;
use std::net::SocketAddr;
use std::time::Duration;

const DEFAULT_LISTEN: &str = "127.0.0.1:8090";
const MIN_EXPLICIT_TOKEN_LEN: usize = 24;

struct Cli {
    listen: SocketAddr,
    open_browser: bool,
    help: bool,
}

fn parse_args() -> Result<Cli, String> {
    let mut listen: SocketAddr = std::env::var("DIAN_CONSOLE_ADDR")
        .unwrap_or_else(|_| DEFAULT_LISTEN.to_string())
        .parse()
        .map_err(|_| "DIAN_CONSOLE_ADDR debe tener el formato IP:puerto".to_string())?;
    let mut open_browser = false;
    let mut help = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" | "-l" => {
                let value = args
                    .next()
                    .ok_or_else(|| "Falta el valor de --listen".to_string())?;
                listen = value
                    .parse()
                    .map_err(|_| format!("Direccion invalida para --listen: {}", value))?;
            }
            "--open" | "-o" => open_browser = true,
            "--help" | "-h" => help = true,
            other => return Err(format!("Argumento desconocido: {}", other)),
        }
    }
    Ok(Cli {
        listen,
        open_browser,
        help,
    })
}

fn print_help() {
    println!(
        "Dian Console - auditoria local de solo lectura para Dian-Service

Uso:
  DATABASE_URL=postgres://... dian-console [--open] [--listen 127.0.0.1:8090]

Opciones:
  -l, --listen <IP:puerto>  Direccion de escucha (por defecto 127.0.0.1:8090)
  -o, --open                Abrir el panel en el navegador predeterminado
  -h, --help                Mostrar esta ayuda

Variables:
  DATABASE_URL              Obligatoria. Se recomienda un rol PostgreSQL de solo lectura.
  DIAN_CONSOLE_TOKEN        Opcional. Si falta en loopback se genera un token efimero.
  DIAN_CONSOLE_ADDR         Alternativa a --listen.
  RUST_LOG                  Filtro de trazas (por defecto info,sqlx=warn).

La consola no aplica migraciones, no modifica datos y no es parte de los crates que se
consumen como libreria. Para exponerla fuera de loopback exige DIAN_CONSOLE_TOKEN."
    );
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(error) = result {
        tracing::warn!(error = %error, "No se pudo abrir el navegador automaticamente");
    }
}

fn exit_with(message: &str) -> ! {
    eprintln!("dian-console: {}", message);
    std::process::exit(2);
}

#[tokio::main]
async fn main() {
    observability::init_tracing("info,sqlx=warn");

    let cli = parse_args().unwrap_or_else(|message| exit_with(&message));
    if cli.help {
        print_help();
        return;
    }
    let database_url = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        exit_with("Falta DATABASE_URL. Use el mismo PostgreSQL del api-server y del worker.")
    });
    let (token, ephemeral_token) = match std::env::var("DIAN_CONSOLE_TOKEN") {
        Ok(value) if value.trim().len() >= MIN_EXPLICIT_TOKEN_LEN => {
            (value.trim().to_string(), false)
        }
        Ok(value) if !value.trim().is_empty() => exit_with(&format!(
            "DIAN_CONSOLE_TOKEN es demasiado corto; use al menos {} caracteres",
            MIN_EXPLICIT_TOKEN_LEN
        )),
        _ if is_loopback(&cli.listen) => {
            let generated = generate_token();
            (generated, true)
        }
        _ => exit_with(
            "DIAN_CONSOLE_TOKEN es obligatorio cuando --listen no es una direccion loopback",
        ),
    };

    let pool = PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&database_url)
        .await
        .unwrap_or_else(|error| {
            exit_with(&format!(
                "No se pudo conectar a PostgreSQL para la consola: {}",
                error
            ))
        });
    sqlx::query("SELECT 1")
        .execute(&pool)
        .await
        .unwrap_or_else(|error| exit_with(&format!("PostgreSQL no respondio: {}", error)));

    let listener = tokio::net::TcpListener::bind(cli.listen)
        .await
        .unwrap_or_else(|error| exit_with(&format!("No se pudo abrir {}: {}", cli.listen, error)));
    let local_addr = listener.local_addr().unwrap_or(cli.listen);
    let url = format!("http://{}", local_addr);

    print_console_access(&url, &token, ephemeral_token, &cli.listen);
    if cli.open_browser {
        open_browser(&url);
    }

    let state = ConsoleState {
        pool,
        token_hash: hash_token(&token).into(),
        version: env!("CARGO_PKG_VERSION"),
    };
    let app = router(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .unwrap_or_else(|error| exit_with(&format!("La consola se detuvo con error: {}", error)));
}

fn print_console_access(url: &str, token: &str, ephemeral: bool, listen: &SocketAddr) {
    println!();
    println!("Dian Console - auditoria de solo lectura");
    println!("URL:   {}", url);
    if ephemeral {
        println!("Token efimero (solo se muestra una vez): {}", token);
    }
    if is_loopback(listen) {
        println!("Acceso restringido a loopback. Pegue el token en la pantalla de acceso.");
    } else {
        println!("Escuchando fuera de loopback con el DIAN_CONSOLE_TOKEN configurado.");
    }
    println!("Pulse Ctrl+C para detener la consola. Use --open para abrir el navegador.");
    println!();
}

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use college_planner::api::{AppState, router};
use college_planner::config::Settings;
use college_planner::db::Db;
use college_planner::logging;
use college_planner::services::auth::bootstrap_admin;

fn bind_address() -> String {
    std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8000".into())
}

/// Used by the container health check, so the image needs no extra tools.
fn healthcheck() -> bool {
    let port = bind_address()
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8000u16);
    let check = || -> std::io::Result<bool> {
        let mut stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        stream.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        Ok(response.starts_with("HTTP/1.1 200"))
    };
    check().unwrap_or(false)
}

async fn shutdown_signal() {
    let interrupt = tokio::signal::ctrl_c();
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("SIGTERM handler can be installed");
    tokio::select! {
        _ = interrupt => {}
        _ = terminate.recv() => {}
    }
}

async fn serve() -> Result<(), String> {
    let settings = Settings::load()?;
    logging::init(&settings.log_dir);
    let db = Db::connect(&settings.database_url).await?;
    db.migrate().await?;
    bootstrap_admin(&db, &settings)
        .await
        .map_err(|e| format!("could not create the admin account: {e:?}"))?;

    let state = AppState::new(db, settings)?;
    let static_dir = PathBuf::from(std::env::var("STATIC_DIR").unwrap_or_else(|_| "static".into()));
    let address = bind_address();
    let listener = tokio::net::TcpListener::bind(&address)
        .await
        .map_err(|e| format!("could not listen on {address}: {e}"))?;
    logging::log(
        "INFO",
        "college_planner",
        "server started",
        &[("address", address.into())],
    );
    axum::serve(listener, router(state, Some(static_dir)))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| e.to_string())
}

#[tokio::main]
async fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        return if healthcheck() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    match serve().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("college-planner: {message}");
            ExitCode::FAILURE
        }
    }
}

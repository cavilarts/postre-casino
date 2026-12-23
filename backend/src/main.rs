mod db;
mod lobby;
mod poker;
mod protocol;
mod table;
mod web;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::lobby::Lobby;
use crate::web::AppState;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "poker_server=info,tower_http=info".into()),
        )
        .init();

    // Relative to the working directory (`backend/` when run with cargo), so a
    // copied or containerized binary serves the UI next to it, not the checkout
    // it was built in.
    let static_dir = std::env::var("STATIC_DIR").map_or_else(|_| PathBuf::from("../frontend/dist"), PathBuf::from);
    let index = static_dir.join("index.html");
    if !index.is_file() {
        tracing::warn!(
            "no index.html in {} ({}): the UI will return 404s. Build the frontend or set STATIC_DIR",
            static_dir.display(),
            std::path::absolute(&static_dir)
                .unwrap_or_else(|_| static_dir.clone())
                .display(),
        );
    }

    let database_url = std::env::var("DATABASE_URL").unwrap_or_else(|_| db::DEFAULT_URL.into());
    let db = match db::connect(&database_url).await {
        Ok(pool) => pool,
        Err(err) => {
            tracing::error!("can't open the database at {database_url}: {err}");
            std::process::exit(1);
        }
    };

    let state = AppState {
        db,
        lobby: Arc::new(Lobby::default()),
        trust_proxy: std::env::var("TRUST_PROXY").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")),
    };

    let app = web::router(state)
        .fallback_service(ServeDir::new(&static_dir).fallback(ServeFile::new(index)))
        .layer(TraceLayer::new_for_http());

    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .expect("failed to bind port");
    tracing::info!("poker server listening on http://localhost:{port}");
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .await
        .expect("server error");
}

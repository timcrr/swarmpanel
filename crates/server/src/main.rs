mod auth;
mod claim;
mod config;
mod error;
mod json;
mod logs;
mod models;
mod routes_admin;
mod routes_agent;
mod settings;
mod state;
mod tokens;
mod vk;
mod worker;

use std::{path::Path, sync::Arc};

use axum::{
    extract::DefaultBodyLimit,
    http::StatusCode,
    middleware,
    routing::{delete, get, post},
    Router,
};
use mongodb::{bson::doc, Client};
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

use crate::config::Config;
use crate::state::{init_indexes, AppState, SharedState};

fn router(state: SharedState) -> Router {
    let admin = Router::new()
        .route("/me", get(routes_admin::me))
        .route("/auth/logout", post(routes_admin::logout))
        .route(
            "/links",
            get(routes_admin::list_links).post(routes_admin::create_link),
        )
        .route("/links/import", post(routes_admin::import_links))
        .route(
            "/links/bulk-status",
            post(routes_admin::set_all_link_status),
        )
        .route(
            "/link-groups",
            get(routes_admin::list_link_groups)
                .post(routes_admin::create_link_group)
                .patch(routes_admin::update_link_group)
                .delete(routes_admin::delete_link_group),
        )
        .route(
            "/links/{id}",
            delete(routes_admin::delete_link).patch(routes_admin::update_link),
        )
        .route("/links/{id}/status", post(routes_admin::set_link_status))
        .route(
            "/contents",
            get(routes_admin::list_contents).post(routes_admin::create_content),
        )
        .route("/contents/{id}", delete(routes_admin::delete_content))
        .route(
            "/contents/{id}/status",
            post(routes_admin::set_content_status),
        )
        .route("/contents/{id}/edit", post(routes_admin::update_content))
        .route("/contents/{id}/media", get(routes_admin::get_content_media))
        .route(
            "/machines",
            get(routes_admin::list_machines).post(routes_admin::create_machine),
        )
        .route("/machines/{id}", delete(routes_admin::delete_machine))
        .route(
            "/machines/{id}/rotate",
            post(routes_admin::rotate_machine_token),
        )
        .route("/machines/{id}/toggle", post(routes_admin::toggle_machine))
        .route(
            "/assignments",
            get(routes_admin::list_assignments).delete(routes_admin::clear_assignments),
        )
        .route("/assignments/{id}", delete(routes_admin::delete_assignment))
        .route(
            "/assignments/{id}/release",
            post(routes_admin::release_assignment),
        )
        .route("/join-requests", get(routes_admin::list_join_requests))
        .route(
            "/join-requests/{id}/complete",
            post(routes_admin::complete_join_request),
        )
        .route("/stats", get(routes_admin::stats))
        .route("/worker", get(routes_admin::get_worker))
        .route("/worker/start", post(routes_admin::start_worker))
        .route("/worker/stop", post(routes_admin::stop_worker))
        .route("/worker/mode", post(routes_admin::set_worker_mode))
        .route("/logs", get(routes_admin::get_logs))
        .route(
            "/settings",
            get(routes_admin::get_settings).put(routes_admin::update_settings),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::admin_auth,
        ))
        .fallback(api_not_found);

    let agent = Router::new()
        .route("/claim", post(routes_agent::claim_work))
        .route("/heartbeat", post(routes_agent::heartbeat))
        .route("/assignments/{id}/heartbeat", post(routes_agent::heartbeat))
        .route("/assignments/{id}/complete", post(routes_agent::complete))
        .route("/assignments/{id}/fail", post(routes_agent::fail))
        .route("/assignments/{id}/release", post(routes_agent::release))
        .route("/contents/{id}/media", get(routes_agent::content_media))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::agent_auth,
        ))
        .fallback(api_not_found);

    let web_dir = state.cfg.web_dir.clone();
    let index = Path::new(&web_dir).join("index.html");
    let static_files = ServeDir::new(&web_dir).fallback(ServeFile::new(index));

    Router::new()
        .route("/healthz", get(health))
        .route("/api/auth/login", post(routes_admin::login))
        .nest("/api/agent", agent)
        .nest("/api", admin)
        .fallback_service(static_files)
        .layer(DefaultBodyLimit::max(
            state.cfg.max_upload_mb.max(1) * 1024 * 1024,
        ))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn health() -> &'static str {
    "ok"
}

async fn api_not_found() -> (StatusCode, &'static str) {
    (StatusCode::NOT_FOUND, "не найдено")
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .finish()
        .with(logs::CaptureLayer)
        .init();

    let cfg = Config::from_env();
    tracing::info!(db = %cfg.mongo_db, "connecting to mongodb");

    let client = Client::with_uri_str(&cfg.mongo_uri).await?;
    let db = client.database(&cfg.mongo_db);
    db.run_command(doc! { "ping": 1 }).await?;

    let state = Arc::new(AppState::new(cfg.clone(), db));
    init_indexes(&state).await?;
    settings::load_or_init(&state).await?;
    claim::init_daily_counters(&state).await?;
    tokio::fs::create_dir_all(&cfg.upload_dir).await?;
    claim::spawn_reaper(state.clone());
    worker::spawn(state.clone());

    let app = router(state);
    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    tracing::info!("swarmpanel listening on http://{}", cfg.bind);
    axum::serve(listener, app).await?;
    Ok(())
}

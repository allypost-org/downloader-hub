use std::sync::Arc;

use app_database::Database;
use arc_swap::ArcSwapOption;
use axum::{
    Router,
    extract::FromRef,
    middleware::from_fn,
    routing::{delete, get, patch, post},
};
use axum_extra::extract::cookie::Key;
use tower_http::catch_panic::CatchPanicLayer;
use tracing::{debug, error, info};

use super::ComponentResult;
use crate::cmd::run::{components::central::CentralClient, config::AdminHttpConfig};

pub mod auth;
pub mod csrf;
pub mod envelope;
pub mod routes;
pub mod spa;
pub mod stream;

#[derive(Clone)]
pub struct AppState {
    pub session_key: Arc<auth::SessionKey>,
    pub central: Arc<ArcSwapOption<CentralClient>>,
    pub bus: stream::LiveBus,
    pub db: Arc<Database>,
}

impl AppState {
    #[must_use]
    pub fn central(&self) -> Option<Arc<CentralClient>> {
        self.central.load_full()
    }
}

impl FromRef<AppState> for Key {
    fn from_ref(state: &AppState) -> Self {
        state.session_key.cookie_key()
    }
}

impl FromRef<AppState> for stream::LiveBus {
    fn from_ref(state: &AppState) -> Self {
        state.bus.clone()
    }
}

pub async fn run(
    config: AdminHttpConfig,
    central: Arc<ArcSwapOption<CentralClient>>,
    session_secret: Arc<str>,
    db: Arc<Database>,
) -> ComponentResult {
    let session_key = Arc::new(auth::SessionKey::new(session_secret.as_bytes()));
    info!("starting live sources");
    let bus = stream::LiveBus::spawn_sources(&db);
    let state = AppState {
        session_key: session_key.clone(),
        central,
        bus,
        db,
    };

    let app = create_router(state);

    let listener = match tokio::net::TcpListener::bind(config.bind_addr()).await {
        Ok(l) => l,
        Err(e) => {
            error!(?e, addr = %config.bind_addr(), "Failed to bind admin HTTP server");
            return Err(super::ComponentError::Bind(e));
        }
    };
    info!(addr = %config.bind_addr(), "Admin HTTP server listening");

    axum::serve(listener, app.into_make_service())
        .await
        .map_err(|e| {
            error!(?e, "Admin HTTP server failed");
            super::ComponentError::Serve(e)
        })?;

    debug!("Admin HTTP server exited");
    Ok(())
}

fn create_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(spa::index_html))
        .route("/assets/{*path}", get(spa::serve_asset))
        .route("/{*path}", get(spa::index_html))
        .nest("/api/admin", api_router())
        .layer(CatchPanicLayer::new())
        .with_state(state)
}

fn api_router() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(routes::login))
        .route("/auth/logout", post(routes::logout))
        .route("/auth/me", get(routes::me))
        .route("/stream", get(stream::ws_stream))
        .route("/requests", get(routes::list_requests))
        .route("/requests/by-user", get(routes::list_requests_by_user))
        .route("/requests/by-place", get(routes::list_requests_by_place))
        .route("/requests/counts", get(routes::list_counts))
        .route(
            "/requests/{id}",
            get(routes::request).delete(routes::remove_request),
        )
        .route("/requests/{id}/retry", post(routes::retry_request))
        .route("/requests/{id}/cancel", post(routes::cancel_request))
        .route(
            "/requests/{id}/clear-refusals",
            post(routes::clear_refusals),
        )
        .route("/metrics", get(routes::metrics))
        .route("/log-settings", get(routes::list_log_settings))
        .route(
            "/log-settings/{scope}",
            axum::routing::put(routes::set_log_settings),
        )
        .route(
            "/secrets",
            get(routes::list_secrets).post(routes::set_secret),
        )
        .route("/secrets/{name}", delete(routes::remove_secret))
        .route(
            "/authed",
            get(routes::list_authed).post(routes::create_authed),
        )
        .route("/authed/{id}", delete(routes::remove_authed))
        .route("/authed/{id}/revoke", post(routes::revoke_authed))
        .route("/authed/{id}/rotate", post(routes::rotate_authed))
        .route("/central/sessions", get(routes::central_sessions))
        .route(
            "/central/parked-workers",
            get(routes::central_parked_workers),
        )
        .route("/accounts/users", get(routes::list_account_users))
        .route("/accounts/places", get(routes::list_account_places))
        .route("/accounts/users/{id}", patch(routes::update_account_user))
        .route(
            "/accounts/users/{id}/refresh",
            post(routes::refresh_account_user),
        )
        .route("/accounts/places/{id}", patch(routes::update_account_place))
        .route(
            "/accounts/places/{id}/refresh",
            post(routes::refresh_account_place),
        )
        .route(
            "/accounts/refresh-stale",
            post(routes::refresh_stale_accounts),
        )
        .route(
            "/requests/backfill-ordered-refs",
            post(routes::backfill_ordered_refs),
        )
        .route(
            "/restrictions",
            get(routes::list_restrictions).post(routes::create_restriction),
        )
        .route(
            "/restrictions/{id}",
            delete(routes::remove_restriction).put(routes::replace_restriction),
        )
        .layer(from_fn(csrf::require_timestamp_header))
}

use std::sync::Arc;

use app_database::{
    Database,
    api::authed::{AuthedInfoResponse, NotAuthorizedResponse},
    entity::authed::AuthedForRole,
};
use app_peer_comms::{
    PeeringEndpoint,
    ticket::targeted::{TargetedTicket, TicketTarget},
};
use axum::{
    Extension,
    extract::State,
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    response::IntoResponse,
};
use tracing::error;

use crate::cmd::central::components::metrics;

pub async fn join_ticket(
    State(db): State<Arc<Database>>,
    Extension(peering): Extension<Arc<PeeringEndpoint>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(info) = require_authed(&db, &headers).await else {
        return super::V1Response::err(
            StatusCode::UNAUTHORIZED,
            "Missing or invalid `Authorization: Bearer <api_key>` header",
        );
    };

    let info = match info {
        AuthedInfoResponse::NotAuthorized(NotAuthorizedResponse { error }) => {
            return super::V1Response::err(StatusCode::UNAUTHORIZED, error);
        }
        AuthedInfoResponse::Authorized(info) => info,
    };

    let ticket = TargetedTicket::new(peering.join_ticket().await);
    let target = match info.for_role {
        AuthedForRole::Worker => TicketTarget::Worker,
        AuthedForRole::Bot => TicketTarget::Bot,
        AuthedForRole::Admin => TicketTarget::Admin,
    };

    super::V1Response::ok(serde_json::json!({
        "ticket": ticket.to_string(target),
    }))
}

pub async fn metrics() -> impl IntoResponse {
    let body = metrics::render();
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")],
        body,
    )
}

pub async fn health() -> impl IntoResponse {
    StatusCode::OK
}

async fn require_authed(db: &Database, headers: &HeaderMap) -> Option<AuthedInfoResponse> {
    let token = extract_bearer(headers)?;
    match db.authed_get_info_by_token(token.into()).await {
        Ok(info) => Some(info),
        Err(e) => {
            error!(?e, "Failed to get authed info");
            None
        }
    }
}

fn extract_bearer(headers: &HeaderMap) -> Option<&str> {
    let header = headers.get("Authorization")?.to_str().ok()?;
    let (auth_type, token) = header.split_once(' ')?;
    if !auth_type.eq_ignore_ascii_case("bearer") {
        return None;
    }
    Some(token.trim())
}

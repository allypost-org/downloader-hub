use std::sync::Arc;

use app_database::Database;
use app_peer_comms::PeeringEndpoint;
use axum::{Extension, Json, Router, routing::get};
use serde_json::json;

pub mod root;

pub fn create_v1_router(peering: Arc<PeeringEndpoint>) -> Router<Arc<Database>> {
    Router::new()
        .route("/join-ticket", get(root::join_ticket))
        .route("/metrics", get(root::metrics))
        .layer(Extension(peering))
}

#[derive(Debug)]
pub struct V1Error {
    pub status_code: http::StatusCode,
    pub error: String,
}

#[derive(Debug)]
pub enum V1Response<T> {
    Ok(T),
    Err(V1Error),
}

impl<T> V1Response<T> {
    pub const fn ok(data: T) -> Self {
        Self::Ok(data)
    }

    pub fn err<TErr>(status_code: http::StatusCode, error: TErr) -> Self
    where
        TErr: Into<String>,
    {
        Self::Err(V1Error {
            status_code,
            error: error.into(),
        })
    }
}

impl<T: serde::Serialize> axum::response::IntoResponse for V1Response<T> {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Ok(data) => Json(json!({
                "status": "ok",
                "data": data,
            }))
            .into_response(),
            Self::Err(V1Error { status_code, error }) => (
                status_code,
                Json(json!({
                    "status": "error",
                    "error": error,
                })),
            )
                .into_response(),
        }
    }
}

use app_requests::{ClientError, reqwest};
use thiserror::Error;

use crate::handler::HandlerError;

#[derive(Debug, Error)]
pub enum ActivityPubError {
    #[error("URL loop detected ({0}). Aborting.")]
    UrlLoop(String),
    #[error(transparent)]
    NoHandlerForSoftware(NoHandlerForSoftware),
    #[error("No handler found for {0:?}")]
    NoHandler(String),
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("Failed to parse URL: {0:?}")]
    ParseNodeUrl(#[source] url::ParseError),
    #[error("Failed to get NodeInfo: {0:?}")]
    NodeInfoRequest(#[source] reqwest::Error),
    #[error("Failed to parse NodeInfo: {0:?}")]
    NodeInfoParse(#[source] serde_json::Error),
    #[error("No NodeInfo URL found")]
    NoNodeInfoUrl,
    #[error(transparent)]
    NodeInfoFetch(reqwest::Error),
    #[error(transparent)]
    InvalidPostUrl(url::ParseError),
    #[error("Failed to get toot info: {0:?}")]
    PostRequest(#[source] reqwest::Error),
    #[error("Failed to parse toot info: {0:?}")]
    PostParse(#[source] reqwest::Error),
}

impl HandlerError for ActivityPubError {}

#[derive(Debug, Error)]
#[error("No handler found for {url:?} on {software} version {version}")]
pub struct NoHandlerForSoftware {
    pub url: String,
    pub software: String,
    pub version: String,
}

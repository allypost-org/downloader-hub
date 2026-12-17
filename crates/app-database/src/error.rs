#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct ConvexClientError(
    // semguard: -typed-errors -- the `convex` client returns `anyhow::Error`; boxing it keeps anyhow out of this library's API
    pub(crate) Box<dyn std::error::Error + Send + Sync>,
);

#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("Database initialized failed: {0}")]
    Init(#[source] ConvexClientError),

    #[error("Failed to connect to database: {0}")]
    FailedToConnect(#[from] tokio::task::JoinError),

    #[error("Database error: {0}")]
    Base(#[source] ConvexClientError),

    #[error("Database response error: {0}")]
    Response(ResponseError),

    #[error("Failed to serialize row: {0}")]
    SerializeToString(#[source] serde_json::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum ResponseError {
    #[error("Failed to deserialize database result: {0}")]
    Deserialize(#[from] serde_json::Error),

    #[error("Got error response from database: {0}")]
    Response(String),

    #[error("Got convex error from response: {0}")]
    ConvexError(#[from] convex::ConvexError),
}

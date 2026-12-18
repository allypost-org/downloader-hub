use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkRequestCancelResult {
    Cancelled,
    AlreadyFinished,
    NotFound,
    Unauthorized,
    BackendError,
}

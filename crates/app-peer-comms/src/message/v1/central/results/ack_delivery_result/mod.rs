use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::message::v1::common::file::FileReference;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimedDelivery {
    pub delivery_attempt_id: Arc<str>,
    pub files: Arc<[FileReference]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkRequestAckResult {
    Claimed(ClaimedDelivery),
    NotWaitingForRequester,
    AlreadyDelivering,
    NotFound,
    Unauthorized,
    BackendError,
}

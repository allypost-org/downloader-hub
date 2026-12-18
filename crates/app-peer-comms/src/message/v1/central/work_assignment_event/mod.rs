use serde::{Deserialize, Serialize};

/// One frame of a `WorkRequestWatchAssignment` server stream.
///
/// `Revoked` means the request was cancelled, deleted or reassigned, so the
/// worker should drop its work. It is sent at most once and ends the stream,
/// as do `Unauthorized` and `BackendError`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkAssignmentEvent {
    Assigned,
    Revoked,
    Unauthorized,
    BackendError,
}

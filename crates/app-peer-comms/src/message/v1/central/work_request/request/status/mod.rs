use app_database::{
    api::requests::{DeliveringStatus, DoneStatus, FailedStatus, InProgressStatus},
    entity::requests::file_reference::FileReference as DbFileReference,
};
use serde::{Deserialize, Serialize};

use crate::message::v1::common::file::{FileReference, FileReferenceError};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDone {
    pub at: u64,
    pub by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusFailed {
    pub at: u64,
    pub by: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusDelivering {
    pub since: u64,
    pub claimed_by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkRequestStatus {
    Pending,
    InProgress(ProgressInfo),
    Done(StatusDone),
    Failed(StatusFailed),
    Delivering(StatusDelivering),
}

impl WorkRequestStatus {
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        matches!(self, Self::Pending)
    }

    #[must_use]
    pub const fn is_in_progress(&self) -> bool {
        matches!(self, Self::InProgress { .. })
    }

    #[must_use]
    pub fn progress_info(&self) -> Option<ProgressInfo> {
        match self {
            Self::InProgress(x) => Some(x.clone()),
            Self::Pending | Self::Done(_) | Self::Failed(_) | Self::Delivering(_) => None,
        }
    }

    #[must_use]
    pub const fn is_done(&self) -> bool {
        matches!(self, Self::Done(_))
    }

    #[must_use]
    pub const fn is_delivering(&self) -> bool {
        matches!(self, Self::Delivering(_))
    }

    #[must_use]
    pub const fn is_failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }

    #[must_use]
    pub fn failed_reason(&self) -> Option<&str> {
        match self {
            Self::Failed(failed) => Some(&failed.reason),
            Self::Pending | Self::InProgress(_) | Self::Done(_) | Self::Delivering(_) => None,
        }
    }

    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.is_done() || self.is_failed()
    }
}

impl TryFrom<app_database::api::requests::RequestStatus> for WorkRequestStatus {
    type Error = WorkRequestStatusError;

    fn try_from(value: app_database::api::requests::RequestStatus) -> Result<Self, Self::Error> {
        match value {
            app_database::api::requests::RequestStatus::Pending => Ok(Self::Pending),
            app_database::api::requests::RequestStatus::InProgress(InProgressStatus {
                since,
                by,
                message,
                waiting_for_requester,
                files_data,
            }) => Ok(Self::InProgress(ProgressInfo {
                since,
                by,
                message,
                waiting_for_requester: waiting_for_requester.unwrap_or(false),
                files_data: {
                    let files_data = files_data.unwrap_or_else(|| "[]".to_string());
                    let db_files_data =
                        serde_json::from_str::<Vec<DbFileReference>>(&files_data)
                            .map_err(WorkRequestStatusError::InvalidWorkRequestStatus)?;

                    Some(
                        db_files_data
                            .into_iter()
                            .map(|db| {
                                db.try_into()
                                    .map_err(WorkRequestStatusError::InvalidFileReference)
                            })
                            .collect::<Result<Vec<_>, _>>()?,
                    )
                },
            })),
            app_database::api::requests::RequestStatus::Done(DoneStatus { at, by, .. }) => {
                Ok(Self::Done(StatusDone { at, by }))
            }
            app_database::api::requests::RequestStatus::Failed(FailedStatus { at, by, reason }) => {
                Ok(Self::Failed(StatusFailed { at, by, reason }))
            }
            app_database::api::requests::RequestStatus::Delivering(DeliveringStatus {
                since,
                claimed_by,
                ..
            }) => Ok(Self::Delivering(StatusDelivering { since, claimed_by })),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WorkRequestStatusError {
    #[error("Invalid work request status: {0}")]
    InvalidWorkRequestStatus(serde_json::Error),

    #[error("Invalid file reference: {0}")]
    InvalidFileReference(#[from] FileReferenceError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressInfo {
    pub since: u64,
    pub by: String,
    pub message: Option<String>,
    pub waiting_for_requester: bool,
    pub files_data: Option<Vec<FileReference>>,
}

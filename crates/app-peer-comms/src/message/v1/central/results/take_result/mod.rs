use serde::{Deserialize, Serialize};

use crate::message::v1::{central::work_request::request::WorkRequestError, common::RequestId};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TakeResultErr {
    pub request_id: RequestId,
    pub message: TakeResultErrMessage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TakeResult {
    Err(TakeResultErr),
    Ok(Box<crate::message::v1::central::work_request::request::WorkRequest>),
}

impl TakeResult {
    #[must_use]
    pub const fn err_message(&self) -> Option<&'static str> {
        match self {
            Self::Err(err) => Some(err.message.msg()),
            Self::Ok(_) => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TakeResultErrMessage {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    RequestAlreadyTaken,
    SomethingWentWrong,
}

impl TakeResultErrMessage {
    #[must_use]
    pub const fn msg(&self) -> &'static str {
        match self {
            Self::RequestNotFound => "Request not found",
            Self::RequestNotInProgress => "Request not in progress",
            Self::RequestNotTakenByYou => "Request not taken by me",
            Self::RequestAlreadyTaken => "Request already taken",
            Self::SomethingWentWrong => "Something went wrong",
        }
    }
}

impl TryFrom<(RequestId, app_database::api::requests::TakeResult)> for TakeResult {
    type Error = TakeResultError;

    fn try_from(
        (request_id, value): (RequestId, app_database::api::requests::TakeResult),
    ) -> Result<Self, Self::Error> {
        match value {
            app_database::api::requests::TakeResult::RequestNotFound => {
                Ok(Self::Err(TakeResultErr {
                    request_id,
                    message: TakeResultErrMessage::RequestNotFound,
                }))
            }
            app_database::api::requests::TakeResult::RequestNotInProgress => {
                Ok(Self::Err(TakeResultErr {
                    request_id,
                    message: TakeResultErrMessage::RequestNotInProgress,
                }))
            }
            app_database::api::requests::TakeResult::RequestNotTakenByYou => {
                Ok(Self::Err(TakeResultErr {
                    request_id,
                    message: TakeResultErrMessage::RequestNotTakenByYou,
                }))
            }
            app_database::api::requests::TakeResult::RequestAlreadyTaken => {
                Ok(Self::Err(TakeResultErr {
                    request_id,
                    message: TakeResultErrMessage::RequestAlreadyTaken,
                }))
            }
            app_database::api::requests::TakeResult::Ok(data) => {
                Ok(Self::Ok(Box::new(data.as_ref().try_into()?)))
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TakeResultError {
    #[error("Invalid work request: {0}")]
    InvalidWorkRequest(#[from] WorkRequestError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreeResultInfo {
    pub request_id: RequestId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FreeResult {
    RequestNotFound(FreeResultInfo),
    RequestNotInProgress(FreeResultInfo),
    RequestNotTakenByYou(FreeResultInfo),
    Ok(FreeResultInfo),
    BackendError(FreeResultInfo),
    Unauthorized(FreeResultInfo),
}

impl FreeResult {
    #[must_use]
    pub const fn request_id(&self) -> &RequestId {
        match self {
            Self::RequestNotFound(info)
            | Self::RequestNotInProgress(info)
            | Self::RequestNotTakenByYou(info)
            | Self::Ok(info)
            | Self::BackendError(info)
            | Self::Unauthorized(info) => &info.request_id,
        }
    }
}

impl From<(RequestId, app_database::api::requests::FreeResult)> for FreeResult {
    fn from((request_id, value): (RequestId, app_database::api::requests::FreeResult)) -> Self {
        match value {
            app_database::api::requests::FreeResult::RequestNotFound => {
                Self::RequestNotFound(FreeResultInfo { request_id })
            }
            app_database::api::requests::FreeResult::RequestNotInProgress => {
                Self::RequestNotInProgress(FreeResultInfo { request_id })
            }
            app_database::api::requests::FreeResult::RequestNotTakenByYou => {
                Self::RequestNotTakenByYou(FreeResultInfo { request_id })
            }
            app_database::api::requests::FreeResult::Ok => Self::Ok(FreeResultInfo { request_id }),
        }
    }
}

impl From<(RequestId, app_database::api::requests::RefuseResult)> for FreeResult {
    fn from((request_id, value): (RequestId, app_database::api::requests::RefuseResult)) -> Self {
        match value {
            app_database::api::requests::RefuseResult::RequestNotFound => {
                Self::RequestNotFound(FreeResultInfo { request_id })
            }
            app_database::api::requests::RefuseResult::RequestNotInProgress => {
                Self::RequestNotInProgress(FreeResultInfo { request_id })
            }
            app_database::api::requests::RefuseResult::RequestNotTakenByYou => {
                Self::RequestNotTakenByYou(FreeResultInfo { request_id })
            }
            app_database::api::requests::RefuseResult::Ok => {
                Self::Ok(FreeResultInfo { request_id })
            }
        }
    }
}

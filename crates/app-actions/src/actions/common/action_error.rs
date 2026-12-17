use thiserror::Error;

use crate::actions::common::action_failure::{
    ActionFailure, CompactMediaError, OcrImageError, RemoveBackgroundError, RenameToIdError,
    SplitScenesError,
};

#[derive(Debug, Error)]
pub enum ActionError {
    #[error(transparent)]
    FailedAction(#[from] ActionFailure),
    #[error(transparent)]
    JoinError(#[from] tokio::task::JoinError),
}

impl ActionError {
    #[must_use]
    pub const fn should_send_as_response(&self) -> bool {
        matches!(self, Self::FailedAction(_))
    }
}

impl From<OcrImageError> for ActionError {
    fn from(value: OcrImageError) -> Self {
        Self::FailedAction(value.into())
    }
}

impl From<CompactMediaError> for ActionError {
    fn from(value: CompactMediaError) -> Self {
        Self::FailedAction(value.into())
    }
}

impl From<RemoveBackgroundError> for ActionError {
    fn from(value: RemoveBackgroundError) -> Self {
        Self::FailedAction(value.into())
    }
}

impl From<SplitScenesError> for ActionError {
    fn from(value: SplitScenesError) -> Self {
        Self::FailedAction(value.into())
    }
}

impl From<RenameToIdError> for ActionError {
    fn from(value: RenameToIdError) -> Self {
        Self::FailedAction(value.into())
    }
}

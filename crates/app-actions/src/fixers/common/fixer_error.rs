use std::path::PathBuf;

use thiserror::Error;

use crate::fixers::common::{
    command::{CmdError, CmdOutputErr},
    fix_failure::{CropError, FixFailure},
};

#[derive(Debug, Error)]
pub enum FixerError {
    #[error(transparent)]
    CommandError(#[from] CmdError),
    #[error(transparent)]
    FailedFix(#[from] FixFailure),
    #[error(transparent)]
    FailedToResolvePath(PathResolveFailed),
    #[error(transparent)]
    FailedToCanonicalizePath(PathCanonicalizeFailed),
    #[error(transparent)]
    JoinError(#[from] tokio::task::JoinError),
    #[error("File {0:?} not found")]
    FileNotFound(PathBuf),
    #[error("{0:?} is not a file")]
    NotAFile(PathBuf),
}

#[derive(Debug, Error)]
#[error("Failed to resolve path {path:?}: {source:?}")]
pub struct PathResolveFailed {
    pub path: PathBuf,
    #[source]
    pub source: std::io::Error,
}

#[derive(Debug, Error)]
#[error("Failed to canonicalize path {path:?}: {source:?}")]
pub struct PathCanonicalizeFailed {
    pub path: PathBuf,
    #[source]
    pub source: std::io::Error,
}

impl FixerError {
    pub fn failed_fix<T>(err: T) -> Self
    where
        T: Into<FixFailure>,
    {
        Self::FailedFix(err.into())
    }

    #[must_use]
    pub const fn should_send_as_response(&self) -> bool {
        matches!(self, Self::FailedFix(_))
    }
}

impl From<CropError> for FixerError {
    fn from(val: CropError) -> Self {
        Self::FailedFix(val.into())
    }
}

impl From<CmdOutputErr> for FixerError {
    fn from(err: CmdOutputErr) -> Self {
        Self::CommandError(CmdError::Decode(err))
    }
}

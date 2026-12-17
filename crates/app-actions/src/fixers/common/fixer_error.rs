use std::path::PathBuf;

use thiserror::Error;

use crate::handler::HandlerFailure;

#[derive(Debug, Error)]
pub enum FixerError {
    #[error(transparent)]
    Handler(#[from] HandlerFailure),
    #[error(transparent)]
    FailedToResolvePath(PathResolveFailed),
    #[error(transparent)]
    FailedToCanonicalizePath(PathCanonicalizeFailed),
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

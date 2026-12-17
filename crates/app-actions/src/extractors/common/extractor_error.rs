use thiserror::Error;

use crate::handler::HandlerFailure;

#[derive(Debug, Error)]
pub enum ExtractorError {
    #[error(transparent)]
    Handler(#[from] HandlerFailure),
    #[error("No extractor found")]
    NoExtractor,
}

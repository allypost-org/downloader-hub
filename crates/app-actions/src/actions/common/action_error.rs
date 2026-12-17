use thiserror::Error;

use crate::handler::HandlerFailure;

#[derive(Debug, Error)]
pub enum ActionError {
    #[error(transparent)]
    Handler(#[from] HandlerFailure),
}

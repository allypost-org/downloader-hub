use std::{convert::Infallible, error::Error, fmt::Debug};

use app_config::{EntryCategory, EntryId};
use futures::future::BoxFuture;

use crate::ActionCtx;

/// Metadata shared by every action, downloader, extractor and fixer.
///
/// `NAME` is the operator-facing identity: it is what `--disable-action-entry
/// <category>:<name>` matches (case-insensitively) and what workers advertise
/// to central, so renaming it is a breaking config change.
pub trait HandlerMeta: Debug + Send + Sync + 'static {
    const NAME: &'static str;

    fn description(&self) -> &'static str;

    fn can_run(&self, _ctx: &ActionCtx) -> impl Future<Output = bool> + Send {
        async { true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    UserFacing,
    Soft,
    Internal,
}

pub trait HandlerError: Error + Send + Sync + 'static {
    fn kind(&self) -> FailureKind {
        FailureKind::UserFacing
    }
}

impl HandlerError for Infallible {}

#[derive(Debug, thiserror::Error)]
#[error("{source}")]
pub struct HandlerFailure {
    pub handler: EntryId,
    pub kind: FailureKind,
    #[source]
    // semguard: -typed-errors -- plugin boundary: callers can't name each handler's error type
    source: Box<dyn Error + Send + Sync>,
}

impl HandlerFailure {
    pub fn new<E: HandlerError>(handler: EntryId, error: E) -> Self {
        Self {
            handler,
            kind: error.kind(),
            source: Box::new(error),
        }
    }

    #[must_use]
    pub fn downcast_ref<E: HandlerError>(&self) -> Option<&E> {
        self.source.downcast_ref()
    }
}

/// Object-safe view of [`HandlerMeta`], implemented for every handler.
pub trait HandlerInfo: Debug + Send + Sync {
    fn name(&self) -> &'static str;

    fn description(&self) -> &'static str;

    fn can_run<'a>(&'a self, ctx: &'a ActionCtx) -> BoxFuture<'a, bool>;
}

impl<T: HandlerMeta> HandlerInfo for T {
    fn name(&self) -> &'static str {
        T::NAME
    }

    fn description(&self) -> &'static str {
        HandlerMeta::description(self)
    }

    fn can_run<'a>(&'a self, ctx: &'a ActionCtx) -> BoxFuture<'a, bool> {
        Box::pin(HandlerMeta::can_run(self, ctx))
    }
}

/// Implemented for each category's erased trait object (`dyn DynAction`, ...).
pub trait HandlerCategory: HandlerInfo {
    const CATEGORY: EntryCategory;

    fn entry_id(&self) -> EntryId {
        EntryId::new(Self::CATEGORY, self.name())
    }
}

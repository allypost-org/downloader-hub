use std::sync::Arc;

use app_config::{EntryCategory, EntryId};
use app_helpers::fs::file_time::transferable_file_times;
pub use common::{FixRequest, FixResult, FixerError};
use tracing::{Instrument, debug, trace, warn};

use crate::{
    ActionCtx,
    handler::{HandlerCategory, HandlerError, HandlerFailure, HandlerInfo, HandlerMeta},
};

mod common;
pub mod handlers;

pub trait Fixer: HandlerMeta {
    type Error: HandlerError;

    fn can_run_for(
        &self,
        _ctx: &ActionCtx,
        _request: &FixRequest,
    ) -> impl Future<Output = bool> + Send {
        async { true }
    }

    fn run(
        &self,
        ctx: &ActionCtx,
        request: &FixRequest,
    ) -> impl Future<Output = Result<FixResult, Self::Error>> + Send;

    #[must_use]
    fn entry_id() -> EntryId
    where
        Self: Sized,
    {
        EntryId::new(EntryCategory::Fixer, Self::NAME)
    }
}

/// Type-erased [`Fixer`], implemented for every fixer. Don't implement it by
/// hand.
#[async_trait::async_trait]
pub trait DynFixer: HandlerInfo {
    async fn can_run_for(&self, ctx: &ActionCtx, request: &FixRequest) -> bool;

    async fn run(&self, ctx: &ActionCtx, request: &FixRequest) -> Result<FixResult, FixerError>;
}

#[async_trait::async_trait]
impl<T: Fixer> DynFixer for T {
    async fn can_run_for(&self, ctx: &ActionCtx, request: &FixRequest) -> bool {
        Fixer::can_run_for(self, ctx, request).await
    }

    async fn run(&self, ctx: &ActionCtx, request: &FixRequest) -> Result<FixResult, FixerError> {
        Fixer::run(self, ctx, request)
            .await
            .map_err(|e| HandlerFailure::new(T::entry_id(), e).into())
    }
}

impl HandlerCategory for dyn DynFixer {
    const CATEGORY: EntryCategory = EntryCategory::Fixer;
}

pub type FixerEntry = Arc<dyn DynFixer>;

#[tracing::instrument(skip(ctx, request))]
pub async fn fix_file_with(
    ctx: &ActionCtx,
    fixers: Vec<FixerEntry>,
    request: FixRequest,
) -> Result<FixResult, FixerError> {
    let request = request.resolve_path()?.check_path()?;
    debug!(?request, "Fixing file");

    let transfer_file_times = transferable_file_times(&request.file_path);

    let mut req = request.clone();
    for fixer in fixers {
        trace!(?fixer, "Trying fixer");

        if !fixer.can_run_for(ctx, &req).await {
            continue;
        }

        trace!("Running fixer {fixer:?} on {req:?}");

        let result = match fixer
            .run(ctx, &req)
            .instrument(tracing::trace_span!("fixer", fixer = %fixer.name()))
            .await
        {
            Ok(x) => x,
            Err(e) => {
                warn!("Failed to run fixer {fixer:?} on {req:?}: {e:?}");
                continue;
            }
        };

        trace!(?result, "Fixer result");

        req = req.clone_with_path(result.file_path);
    }

    if let Ok(transfer_file_times) = transfer_file_times
        && req.file_path.as_os_str() != request.file_path.as_os_str()
        && let Err(e) = transfer_file_times(&req.file_path)
    {
        warn!("Failed to transfer file times of {request:?} to {req:?}: {e:?}");
    }

    debug!(?req, "Fixed file");

    Ok(FixResult::new(request.clone(), req.file_path))
}

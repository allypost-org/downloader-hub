mod common;
pub mod handlers;

use app_config::{EntryCategory, EntryId};
pub use common::{
    action_error::ActionError,
    action_request::{ActionOptions, ActionRequest},
    action_result::{ActionResult, ActionResultData},
};

use crate::{
    ActionCtx,
    handler::{HandlerCategory, HandlerError, HandlerFailure, HandlerInfo, HandlerMeta},
};

pub trait Action: HandlerMeta {
    type Error: HandlerError;

    fn can_run_for(&self, _req: &ActionRequest) -> impl Future<Output = bool> + Send {
        async { true }
    }

    fn run(
        &self,
        ctx: &ActionCtx,
        req: &ActionRequest,
    ) -> impl Future<Output = Result<ActionResult, Self::Error>> + Send;

    #[must_use]
    fn entry_id() -> EntryId
    where
        Self: Sized,
    {
        EntryId::new(EntryCategory::Action, Self::NAME)
    }
}

/// Type-erased [`Action`], implemented for every action. Don't implement it by
/// hand.
#[async_trait::async_trait]
pub trait DynAction: HandlerInfo {
    async fn can_run_for(&self, req: &ActionRequest) -> bool;

    async fn run(&self, ctx: &ActionCtx, req: &ActionRequest) -> Result<ActionResult, ActionError>;
}

#[async_trait::async_trait]
impl<T: Action> DynAction for T {
    async fn can_run_for(&self, req: &ActionRequest) -> bool {
        Action::can_run_for(self, req).await
    }

    async fn run(&self, ctx: &ActionCtx, req: &ActionRequest) -> Result<ActionResult, ActionError> {
        Action::run(self, ctx, req)
            .await
            .map_err(|e| HandlerFailure::new(T::entry_id(), e).into())
    }
}

impl HandlerCategory for dyn DynAction {
    const CATEGORY: EntryCategory = EntryCategory::Action;
}

pub type ActionEntry = std::sync::Arc<dyn DynAction>;

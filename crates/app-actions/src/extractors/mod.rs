use std::sync::Arc;

use app_config::{EntryCategory, EntryId};
pub use common::{
    ExtractorError,
    extract_info_request::ExtractInfoRequest,
    extracted_info::{ExtractedInfo, ExtractedUrlInfo},
};
use tracing::trace;

use crate::{
    ActionCtx,
    handler::{HandlerCategory, HandlerError, HandlerFailure, HandlerInfo, HandlerMeta},
};

mod common;
pub mod handlers;

pub trait Extractor: HandlerMeta {
    type Error: HandlerError;

    fn can_handle(&self, request: &ExtractInfoRequest) -> impl Future<Output = bool> + Send;

    fn extract_info(
        &self,
        ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> impl Future<Output = Result<ExtractedInfo, Self::Error>> + Send;

    #[must_use]
    fn entry_id() -> EntryId
    where
        Self: Sized,
    {
        EntryId::new(EntryCategory::Extractor, Self::NAME)
    }
}

/// Type-erased [`Extractor`], implemented for every extractor. Don't implement
/// it by hand.
#[async_trait::async_trait]
pub trait DynExtractor: HandlerInfo {
    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool;

    async fn extract_info(
        &self,
        ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, ExtractorError>;
}

#[async_trait::async_trait]
impl<T: Extractor> DynExtractor for T {
    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool {
        Extractor::can_handle(self, request).await
    }

    async fn extract_info(
        &self,
        ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, ExtractorError> {
        Extractor::extract_info(self, ctx, request)
            .await
            .map_err(|e| HandlerFailure::new(T::entry_id(), e).into())
    }
}

impl HandlerCategory for dyn DynExtractor {
    const CATEGORY: EntryCategory = EntryCategory::Extractor;
}

pub type ExtractorEntry = Arc<dyn DynExtractor>;

#[tracing::instrument(skip_all, fields(extractor = %extractor.name()))]
pub async fn extract_info_with(
    ctx: &ActionCtx,
    request: &ExtractInfoRequest,
    extractor: &ExtractorEntry,
) -> Result<ExtractedInfo, ExtractorError> {
    trace!("Extracting info");

    let info = extractor
        .extract_info(ctx, request)
        .await?
        .with_meta(
            "extractor",
            serde_json::json!({ "$extractor": extractor.name() }),
        )
        .dedup_urls();

    Ok(info)
}

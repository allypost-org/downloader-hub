use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, LazyLock},
};

use app_config::EntryId;
use futures::{StreamExt, stream::FuturesUnordered};
use tracing::{Instrument, trace};

use crate::{
    ActionCtx,
    actions::{self, ActionEntry, DynAction},
    downloaders::{self, DownloaderEntry, DownloaderReturn, DynDownloader},
    extractors::{
        self, DynExtractor, ExtractInfoRequest, ExtractedInfo, ExtractorEntry, ExtractorError,
    },
    fixers::{self, DynFixer, FixRequest, FixResult, FixerEntry, FixerError},
    handler::HandlerCategory,
};

static ACTIONS: LazyLock<Vec<Arc<dyn DynAction>>> = LazyLock::new(actions::handlers::all);
static DOWNLOADERS: LazyLock<Vec<Arc<dyn DynDownloader>>> =
    LazyLock::new(downloaders::handlers::all);
static EXTRACTORS: LazyLock<Vec<Arc<dyn DynExtractor>>> = LazyLock::new(extractors::handlers::all);
static FIXERS: LazyLock<Vec<Arc<dyn DynFixer>>> = LazyLock::new(fixers::handlers::all);

#[derive(Debug, Clone)]
pub struct Actions {
    ctx: Arc<ActionCtx>,
    disabled: HashSet<EntryId>,
}

impl Actions {
    #[must_use]
    pub fn new(ctx: Arc<ActionCtx>, disabled_entries: Vec<EntryId>) -> Self {
        Self {
            ctx,
            disabled: disabled_entries.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn ctx(&self) -> &ActionCtx {
        &self.ctx
    }

    #[must_use]
    pub fn is_enabled(&self, id: &EntryId) -> bool {
        !self.disabled.contains(id)
    }

    pub fn all_actions(&self) -> impl Iterator<Item = &ActionEntry> {
        ACTIONS.iter()
    }

    pub fn all_downloaders(&self) -> impl Iterator<Item = &DownloaderEntry> {
        DOWNLOADERS.iter()
    }

    pub fn all_fixers(&self) -> impl Iterator<Item = &FixerEntry> {
        FIXERS.iter()
    }

    pub fn all_extractors(&self) -> impl Iterator<Item = &ExtractorEntry> {
        EXTRACTORS.iter()
    }

    pub async fn enabled_actions(&self) -> Vec<ActionEntry> {
        self.enabled(&ACTIONS).await
    }

    pub async fn enabled_downloaders(&self) -> Vec<DownloaderEntry> {
        self.enabled(&DOWNLOADERS).await
    }

    pub async fn enabled_fixers(&self) -> Vec<FixerEntry> {
        self.enabled(&FIXERS).await
    }

    pub async fn enabled_extractors(&self) -> Vec<ExtractorEntry> {
        self.enabled(&EXTRACTORS).await
    }

    async fn enabled<H>(&self, entries: &[Arc<H>]) -> Vec<Arc<H>>
    where
        H: ?Sized + HandlerCategory,
    {
        let mut enabled = Vec::new();
        for entry in entries {
            if !self.is_enabled(&entry.entry_id()) {
                trace!(?entry, "Handler is disabled");
                continue;
            }
            if entry.can_run(&self.ctx).await {
                enabled.push(entry.clone());
            }
        }
        enabled
    }

    pub async fn first_available_extractor(
        &self,
        request: &ExtractInfoRequest,
    ) -> Option<ExtractorEntry> {
        for extractor in self.enabled_extractors().await {
            if extractor.can_handle(request).await {
                return Some(extractor);
            }
        }
        None
    }

    pub async fn extract_info(
        &self,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, ExtractorError> {
        let extractor = self
            .first_available_extractor(request)
            .await
            .ok_or(ExtractorError::NoExtractor)?;

        trace!(?extractor, "Found extractor");

        extractors::extract_info_with(&self.ctx, request, &extractor).await
    }

    pub async fn download_file<R>(&self, request: R, download_dir: &Path) -> Vec<DownloaderReturn>
    where
        R: Into<ExtractInfoRequest> + Send + Sync + std::fmt::Debug,
    {
        let request = request.into();

        tracing::debug!(?request, "Extracting info");

        let s =
            tracing::info_span!("download_file", request = ?request, download_dir = ?download_dir);

        async move {
            let info = match self.extract_info(&request).await {
                Ok(x) => x,
                Err(e) => {
                    return vec![Err(downloaders::DownloaderError::FallibleFailed(format!(
                        "Failed to extract info from {request:?}: <u>{e}</u>"
                    )))];
                }
            };

            tracing::debug!(?info, "Extracted info");

            let download_requests = info.download_requests(download_dir);

            tracing::debug!(?download_requests, "Download requests");

            let downloaders = self.enabled_downloaders().await;
            let results =
                download_requests
                    .into_iter()
                    .map(|req| {
                        let downloaders = downloaders.clone();
                        async move {
                            downloaders::download_file_with(&self.ctx, &downloaders, &req).await
                        }
                    })
                    .collect::<FuturesUnordered<_>>()
                    .collect::<Vec<_>>()
                    .await;

            tracing::debug!(?results, "Download results");
            results
        }
        .instrument(s)
        .await
    }

    #[tracing::instrument(name = "fix_file", skip_all, fields(request = ?request))]
    pub async fn fix_file<R>(&self, request: R) -> Result<FixResult, FixerError>
    where
        R: Into<FixRequest> + Send + Sync + std::fmt::Debug,
    {
        let fixers = self.enabled_fixers().await;
        fixers::fix_file_with(&self.ctx, fixers, request.into()).await
    }
}

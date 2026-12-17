use std::{
    any::Any,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use app_config::{EntryCategory, EntryId};
use app_requests::UrlWithMeta;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    ActionCtx,
    common::fallible::TaskFallible,
    handler::{FailureKind, HandlerCategory, HandlerError, HandlerInfo, HandlerMeta},
};

pub trait Downloader: HandlerMeta {
    /// Return [`DownloaderError`] directly to pick the wire variant (eg.
    /// `ExceedsMaxFilesize`); any other error is mapped by its
    /// [`HandlerError::kind`].
    type Error: HandlerError;

    fn can_download(&self, request: &DownloadRequest) -> impl Future<Output = bool> + Send;

    fn download(
        &self,
        ctx: &ActionCtx,
        req: &DownloadRequest,
    ) -> impl Future<Output = Result<DownloadResult, Self::Error>> + Send;

    #[must_use]
    fn entry_id() -> EntryId
    where
        Self: Sized,
    {
        EntryId::new(EntryCategory::Downloader, Self::NAME)
    }
}

/// Type-erased [`Downloader`], implemented for every downloader. Don't
/// implement it by hand.
#[async_trait::async_trait]
pub trait DynDownloader: HandlerInfo {
    async fn can_download(&self, request: &DownloadRequest) -> bool;

    async fn download(&self, ctx: &ActionCtx, req: &DownloadRequest) -> DownloaderReturn;
}

#[async_trait::async_trait]
impl<T: Downloader> DynDownloader for T {
    async fn can_download(&self, request: &DownloadRequest) -> bool {
        Downloader::can_download(self, request).await
    }

    async fn download(&self, ctx: &ActionCtx, req: &DownloadRequest) -> DownloaderReturn {
        Downloader::download(self, ctx, req)
            .await
            .map_err(|e| DownloaderError::from_handler(&e))
    }
}

impl HandlerCategory for dyn DynDownloader {
    const CATEGORY: EntryCategory = EntryCategory::Downloader;
}

pub type DownloaderReturn = Result<DownloadResult, DownloaderError>;

#[derive(Debug, Clone, thiserror::Error, Serialize, Deserialize)]
#[error("source exceeds configured max-filesize limit of {limit}")]
pub struct ExceededMaxFilesize {
    pub limit: size::Size,
}

#[derive(Debug, Clone, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "type", content = "data")]
pub enum DownloaderError {
    #[error("Failed to download file: {0}")]
    FallibleFailed(String),
    #[error("Error downloading file: {0}")]
    Error(String),
    #[error(
        "Source exceeds configured max-filesize limit of {limit}",
        limit = .0.limit
    )]
    ExceedsMaxFilesize(ExceededMaxFilesize),
}
impl HandlerError for DownloaderError {
    fn kind(&self) -> FailureKind {
        match self {
            Self::FallibleFailed(_) => FailureKind::Soft,
            Self::Error(_) | Self::ExceedsMaxFilesize(_) => FailureKind::UserFacing,
        }
    }
}

impl DownloaderError {
    fn from_handler<E: HandlerError>(error: &E) -> Self {
        if let Some(e) = (error as &dyn Any).downcast_ref::<Self>() {
            return e.clone();
        }

        match error.kind() {
            FailureKind::Soft => Self::FallibleFailed(error.to_string()),
            FailureKind::UserFacing | FailureKind::Internal => Self::Error(error.to_string()),
        }
    }

    #[must_use]
    pub fn original_message(self) -> String {
        match self {
            Self::FallibleFailed(e) | Self::Error(e) => e,
            Self::ExceedsMaxFilesize(e) => format!(
                "source exceeds configured max-filesize limit of {limit}",
                limit = e.limit
            ),
        }
    }

    #[must_use]
    pub const fn is_soft_error(&self) -> bool {
        matches!(self, Self::FallibleFailed(_))
    }

    #[must_use]
    pub const fn is_max_filesize(&self) -> bool {
        matches!(self, Self::ExceedsMaxFilesize(_))
    }
}

pub type DownloaderEntry = Arc<dyn DynDownloader>;

pub type DownloaderOptions = HashMap<String, serde_json::Value>;

#[derive(Debug, Clone, Serialize)]
pub struct DownloadRequest {
    pub url: UrlWithMeta,
    pub download_dir: PathBuf,
    pub preferred_downloader: Option<&'static str>,
    pub downloader_options: DownloaderOptions,
    pub fallible: TaskFallible,
}
impl DownloadRequest {
    #[must_use]
    pub fn from_url<U>(url: U, download_dir: &Path) -> Self
    where
        U: Into<UrlWithMeta>,
    {
        Self {
            url: url.into(),
            download_dir: download_dir.to_path_buf(),
            preferred_downloader: None,
            downloader_options: HashMap::new(),
            fallible: TaskFallible::default(),
        }
    }

    #[must_use]
    pub fn is_preferred_downloader(&self, name: &str) -> bool {
        self.preferred_downloader == Some(name)
    }

    #[must_use]
    pub const fn has_preferred_downloader(&self) -> bool {
        self.preferred_downloader.is_some()
    }

    #[must_use]
    pub const fn fallibility(&self) -> TaskFallible {
        self.fallible
    }
}
impl DownloadRequest {
    #[must_use]
    pub const fn download_dir(&self) -> &PathBuf {
        &self.download_dir
    }

    #[must_use]
    pub const fn with_preferred_downloader<D: Downloader>(mut self) -> Self {
        self.preferred_downloader = Some(D::NAME);
        self
    }

    #[must_use]
    pub fn with_downloader_option<K, V>(mut self, key: K, value: V) -> Self
    where
        K: Into<String>,
        V: Into<serde_json::Value>,
    {
        self.downloader_options.insert(key.into(), value.into());
        self
    }

    #[must_use]
    pub fn with_downloader_options<T>(mut self, options: T) -> Self
    where
        T: Into<DownloaderOptions>,
    {
        self.downloader_options = options.into();
        self
    }

    #[must_use]
    pub fn with_downloader_options_if<F, T>(self, name: &'static str, options: F) -> Self
    where
        F: FnOnce() -> T,
        T: Into<DownloaderOptions>,
    {
        if self.is_preferred_downloader(name) {
            self.with_downloader_options(options())
        } else {
            self
        }
    }

    #[must_use]
    pub fn downloader_option_raw(&self, key: &str) -> Option<&serde_json::Value> {
        self.downloader_options.get(key)
    }

    #[must_use]
    pub fn downloader_option<T>(&self, key: &str) -> Option<T>
    where
        T: DeserializeOwned,
    {
        let val = self.downloader_options.get(key)?.clone();

        serde_json::from_value(val).ok()
    }

    #[must_use]
    pub fn downloader_options<T>(&self) -> Option<T>
    where
        T: DeserializeOwned,
    {
        let val = match serde_json::to_value(self.downloader_options.clone()) {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!(?e, "Failed to serialize downloader options");
                return None;
            }
        };

        match serde_json::from_value(val) {
            Ok(x) => Some(x),
            Err(e) => {
                tracing::warn!(?e, "Failed to deserialize downloader options");
                None
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadResult {
    pub request: DownloadRequest,
    pub path: PathBuf,
}

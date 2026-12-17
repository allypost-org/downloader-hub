use std::{
    collections::HashMap,
    fmt::Debug,
    path::{Path, PathBuf},
    sync::Arc,
};

use app_config::{EntryCategory, EntryId};
use app_requests::UrlWithMeta;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::common::fallible::TaskFallible;

#[async_trait::async_trait]
#[typetag::serde(tag = "$downloader")]
pub trait Downloader: Debug + Send + Sync {
    fn name(&self) -> &'static str {
        self.typetag_name()
    }

    fn entry_id(&self) -> EntryId {
        EntryId::new(EntryCategory::Downloader, self.name())
    }

    fn description(&self) -> &'static str;

    async fn can_download(&self, request: &DownloadRequest) -> bool;

    async fn download(&self, ctx: &crate::ActionCtx, req: &DownloadRequest) -> DownloaderReturn;
}

impl app_config::AsEntryId for dyn Downloader {
    fn entry_id(&self) -> EntryId {
        EntryId::new(EntryCategory::Downloader, self.name())
    }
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
impl DownloaderError {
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

pub type DownloaderEntry = Arc<dyn Downloader>;

pub type DownloaderOptions = HashMap<String, serde_json::Value>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRequest {
    pub url: UrlWithMeta,
    pub download_dir: PathBuf,
    pub preferred_downloader: Option<DownloaderEntry>,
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
    pub fn is_preferred_downloader(&self, name: &'static str) -> bool {
        self.preferred_downloader
            .as_ref()
            .is_some_and(|x| Downloader::name(x.as_ref()) == name)
    }

    #[must_use]
    pub fn has_preferred_downloader(&self) -> bool {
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
    pub fn with_preferred_downloader<D>(mut self, downloader: DownloaderEntry) -> Self {
        self.preferred_downloader = Some(downloader);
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadResult {
    pub request: DownloadRequest,
    pub path: PathBuf,
}

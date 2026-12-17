use crate::handler::HandlerMeta;
pub mod spotifydown;
pub mod yams;

use std::{path::PathBuf, sync::LazyLock};

use thiserror::Error;
use tracing::warn;
use url::Url;
use zip::result::ZipError;

use crate::{
    ActionCtx,
    downloaders::{DownloadRequest, DownloadResult, Downloader, DownloaderError, DownloaderReturn},
};

static HANDLERS: LazyLock<Vec<ProviderEntry>> = LazyLock::new(|| {
    vec![
        ProviderEntry::new(yams::YamsProvider),
        ProviderEntry::new(spotifydown::SpotifydownProvider),
    ]
    .into_iter()
    .filter(ProviderEntry::enabled)
    .collect()
});

#[derive(Debug, Error)]
pub enum MusicError {
    #[error("Timeout downloading song. Download provider may be down.")]
    ProviderTimeout,
    #[error("Failed to download song from provider: {0}")]
    ProviderRequest(#[from] app_requests::reqwest::Error),
    #[error("Failed to create HTTP client: {0}")]
    Client(#[source] app_requests::ClientError),
    #[error("Failed to download song from provider")]
    ProviderFailed,
    #[error(transparent)]
    InvalidDownloadUrl(url::ParseError),
    #[error("Invalid Spotify URL")]
    InvalidSpotifyUrl,
    #[error("Failed to get song download link: {0}")]
    DownloadLink(String),
    #[error("{0}")]
    ProviderReported(String),
    #[error("Could not find file in zip")]
    NotInZip,
    #[error("Could not determine quality to download")]
    UnknownQuality,
    #[error("Song download timed out")]
    DownloadTimedOut,
    #[error(transparent)]
    Download(#[from] DownloaderError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Zip(#[from] ZipError),
    #[error(transparent)]
    Join(#[from] tokio::task::JoinError),
}

#[derive(Debug, Default)]
pub struct Music;

impl HandlerMeta for Music {
    const NAME: &'static str = "Music";

    fn description(&self) -> &'static str {
        "Download songs from Spotify, Deezer, Tidal, and various other music providers. Depends on \
         external services so may be randomly unavailable."
    }
}

impl Downloader for Music {
    type Error = DownloaderError;

    async fn can_download(&self, request: &DownloadRequest) -> bool {
        Self::supports(request.url.url())
    }

    async fn download(&self, ctx: &ActionCtx, req: &DownloadRequest) -> DownloaderReturn {
        let song_url = req.url.url();

        for handler in HANDLERS.iter() {
            if !handler.supports(song_url) {
                continue;
            }

            match handler.download(ctx, req).await {
                Ok(path) => {
                    return Ok(DownloadResult {
                        path,
                        request: req.clone(),
                    });
                }
                Err(e) => {
                    warn!(?e, "Failed to download song");
                    if let MusicError::Download(
                        error @ DownloaderError::ExceedsMaxFilesize { .. },
                    ) = e
                    {
                        return Err(error);
                    }
                }
            }
        }

        Err(DownloaderError::Error(
            "No handler succeeded for song".to_string(),
        ))
    }
}

impl Music {
    pub fn supports(song_url: &Url) -> bool {
        HANDLERS.iter().any(|handler| handler.supports(song_url))
    }
}

#[derive(Debug)]
struct ProviderEntry {
    provider: Box<dyn SongProvider>,
}
impl ProviderEntry {
    fn new<T>(provider: T) -> Self
    where
        T: SongProvider + 'static,
    {
        Self {
            provider: Box::new(provider),
        }
    }

    #[must_use]
    pub fn supports(&self, url: &Url) -> bool {
        self.provider.supports(url)
    }

    #[must_use]
    pub fn enabled(&self) -> bool {
        self.provider.enabled()
    }

    pub async fn download(
        &self,
        ctx: &ActionCtx,
        request: &DownloadRequest,
    ) -> Result<PathBuf, MusicError> {
        self.provider.download(ctx, request).await
    }
}

#[async_trait::async_trait]
trait SongProvider: std::fmt::Debug + Send + Sync {
    async fn download(
        &self,
        ctx: &ActionCtx,
        request: &DownloadRequest,
    ) -> Result<PathBuf, MusicError>;

    fn supports(&self, song_url: &Url) -> bool;

    fn enabled(&self) -> bool {
        true
    }
}

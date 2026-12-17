use std::{path::PathBuf, sync::LazyLock, time::Duration};

use app_helpers::domain::DomainParser;
use app_requests::{Client, UrlWithMeta};
use regex::Regex;
use serde::Deserialize;
use tracing::{debug, trace, warn};
use url::Url;

use super::MusicError;
use crate::{
    ActionCtx,
    downloaders::{DownloadRequest, Downloader as _, handlers::generic::Generic},
};

const URL_BASE: &str = "https://spotifydown.com";
const API_BASE: &str = "https://api.spotifydown.com";
static PATH_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/track/(?<id>[a-zA-Z0-9]+)").expect("Invalid regex"));

#[derive(Debug)]
pub struct SpotifydownProvider;

#[async_trait::async_trait]
impl super::SongProvider for SpotifydownProvider {
    #[tracing::instrument(skip(self, ctx, request), fields(url = ?request.url.url().as_str()))]
    async fn download(
        &self,
        ctx: &ActionCtx,
        request: &DownloadRequest,
    ) -> Result<PathBuf, MusicError> {
        let download_dir = request.download_dir();
        let song_url = request.url.url();
        debug!("Downloading song");

        let download_url = match Self::download_url(song_url).await {
            Ok(url) => url,
            Err(e) => {
                if matches!(&e, MusicError::ProviderRequest(r) if r.is_timeout()) {
                    warn!(
                        ?e,
                        "Timeout downloading song. Download provider may be down."
                    );
                    return Err(MusicError::ProviderTimeout);
                }
                warn!(?e, "Failed to download song");
                return Err(MusicError::ProviderFailed);
            }
        };

        debug!(?download_url, "Download URL found. Downloading song.");

        let download_url =
            UrlWithMeta::from_url_str(&download_url).map_err(MusicError::InvalidDownloadUrl)?;

        Ok(Generic
            .download(
                ctx,
                &DownloadRequest::from_url(download_url, download_dir)
                    .with_downloader_options(request.downloader_options.clone()),
            )
            .await
            .map(|x| x.path)?)
    }

    fn supports(&self, song_url: &Url) -> bool {
        let Some(root) = DomainParser::domain_root(song_url) else {
            return false;
        };

        root == "spotify.com"
    }

    // Disabled because site added captcha
    fn enabled(&self) -> bool {
        false
    }
}

impl SpotifydownProvider {
    pub async fn download_url(song_url: &Url) -> Result<String, MusicError> {
        let Some(track_id) = PATH_REGEX
            .captures(song_url.path())
            .and_then(|x| x.name("id"))
        else {
            return Err(MusicError::InvalidSpotifyUrl);
        };

        trace!(?track_id, "Got track ID from song URL");

        let api_url = format!("{API_BASE}/download/{id}", id = track_id.as_str());
        trace!(?api_url, "Got API URL for song download request");
        let res = Client::base()
            .map_err(MusicError::Client)?
            .get(api_url)
            .timeout(Duration::from_secs(5))
            .header("origin", URL_BASE)
            .header("referer", URL_BASE)
            .send()
            .await?
            .json::<DownloadResponse>()
            .await?;

        trace!(?res, "Got download response");

        match res {
            DownloadResponse::Error(response) => Err(MusicError::DownloadLink(response.message)),

            DownloadResponse::Success(response) => Ok(response.link),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum DownloadResponse {
    Success(SuccessResponse),
    Error(ErrorResponse),
}

#[derive(Debug, Deserialize)]
struct SuccessResponse {
    link: String,
}

#[derive(Debug, Deserialize)]
struct ErrorResponse {
    message: String,
}

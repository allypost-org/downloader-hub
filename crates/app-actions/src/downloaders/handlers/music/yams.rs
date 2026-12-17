use std::{
    ffi::OsStr,
    path::PathBuf,
    time::{Duration, Instant},
};

use app_requests::{Client, UrlWithMeta};
use serde::Deserialize;
use tracing::{debug, trace, warn};
use url::Url;
use zip::ZipArchive;

use super::MusicError;
use crate::{
    ActionCtx,
    downloaders::{DownloadRequest, Downloader as _, handlers::generic::Generic},
};

const API_URL: &str = "https://yams.tf/api";
const QUALITY_MAP: &[(&str, &str)] = &[
    ("spotify", "very_high"),
    ("qobuz", "27"),
    ("tidal", "3"),
    ("apple", "high"),
    ("deezer", "2"),
];

type YamsId = u64;

#[derive(Debug, Deserialize)]
struct YamsInitialResponse {
    id: YamsId,
}

#[derive(Debug, Deserialize)]
struct YamsStatusResponse {
    id: YamsId,
    // Required so a malformed response fails decoding and hands off to the
    // next provider instead of polling until the timeout.
    status: serde::de::IgnoredAny,
    error: Option<String>,
    url: Option<String>,
}

#[derive(Debug)]
pub struct YamsProvider;

#[async_trait::async_trait]
impl super::SongProvider for YamsProvider {
    #[tracing::instrument(skip(self, ctx, request), fields(url = ?request.url.url().as_str()))]
    async fn download(
        &self,
        ctx: &ActionCtx,
        request: &DownloadRequest,
    ) -> Result<PathBuf, MusicError> {
        let download_dir = request.download_dir();
        let song_url = request.url.url();
        debug!("Downloading song");
        let download_start = Instant::now();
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
        debug!(
            ?download_url,
            took = ?download_start.elapsed(),
            "Download URL found. Downloading song zip."
        );

        let song_zip_path = Generic
            .download(
                ctx,
                &DownloadRequest::from_url(
                    UrlWithMeta::from_url_str(&download_url)
                        .map_err(MusicError::InvalidDownloadUrl)?,
                    download_dir,
                )
                .with_downloader_options(request.downloader_options.clone()),
            )
            .await?;

        debug!(
            ?song_zip_path,
            "Song zip downloaded. Extracting song from zip."
        );

        let song_file_path =
            Self::extract_song_from_zip(download_dir.clone(), song_zip_path.path).await?;

        debug!(?song_file_path, "Song downloaded and extracted");

        Ok(song_file_path)
    }

    fn supports(&self, song_url: &Url) -> bool {
        Self::get_quality(song_url).is_some()
    }
}

impl YamsProvider {
    #[tracing::instrument(skip_all)]
    async fn extract_song_from_zip(
        download_dir: impl Into<PathBuf> + Send + 'static,
        zip_path: impl Into<PathBuf> + Send + 'static,
    ) -> Result<PathBuf, MusicError> {
        tokio::task::spawn_blocking(move || {
            let download_dir = download_dir.into();
            let zip_path = zip_path.into();

            trace!("Extracting song from zip");
            // semguard: -no-blocking-fs -- runs inside spawn_blocking; zip needs a sync Read + Seek
            let zip_file = std::fs::File::open(&zip_path)?;
            let mut zip = ZipArchive::new(zip_file)?;

            trace!("Finding file in zip");

            for i in 0..zip.len() {
                let mut file_in_zip = zip.by_index(i)?;

                if !file_in_zip.is_file() {
                    continue;
                }

                trace!(f = ?file_in_zip.name(), "Found file in zip");

                let file_name = match file_in_zip
                    .enclosed_name()
                    .and_then(|x| x.file_name().map(OsStr::to_os_string))
                {
                    Some(x) => x,
                    None => continue,
                };

                if file_name.to_string_lossy().starts_with('.') {
                    continue;
                }

                trace!(?file_name, "Extracing file from zip");

                let file_path = download_dir.join(file_name);
                // semguard: -no-blocking-fs -- runs inside spawn_blocking; zip needs a sync Read + Seek
                let mut file_on_disk = std::fs::File::create(&file_path)?;

                std::io::copy(&mut file_in_zip, &mut file_on_disk)?;

                return Ok(file_path);
            }

            Err(MusicError::NotInZip)
        })
        .await?
    }

    #[tracing::instrument(skip_all, fields(url = ?song_url.as_str()))]
    async fn download_url(song_url: &Url) -> Result<String, MusicError> {
        debug!("Getting song download URL");
        let download_id = Self::initialize_song_download(song_url).await?;
        Self::wait_for_song_to_finish(download_id).await
    }

    async fn initialize_song_download(song_url: &Url) -> Result<YamsId, MusicError> {
        debug!("Initializing song download");

        let quality = match Self::get_quality(song_url) {
            Some(q) => q,
            None => {
                return Err(MusicError::UnknownQuality);
            }
        };

        let payload = serde_json::json!({
            "url": song_url.as_str(),
            "quality": quality,
            "host": "filehaus",
        });

        trace!(
            ?payload,
            "Sending download request to music download service"
        );

        let resp = Client::base()
            .map_err(MusicError::Client)?
            .post(API_URL)
            .json(&payload)
            .timeout(Duration::from_secs(5))
            .send()
            .await?;

        trace!(?resp, "Response received from music download service");

        resp.json::<YamsInitialResponse>()
            .await
            .map(|x| x.id)
            .map_err(Into::into)
    }

    fn get_quality(song_url: &Url) -> Option<&str> {
        QUALITY_MAP.iter().find_map(|(service, quality)| {
            song_url
                .host_str()
                .unwrap_or_default()
                .find(service)
                .map(|_| *quality)
        })
    }

    async fn wait_for_song_to_finish(download_id: YamsId) -> Result<String, MusicError> {
        debug!("Waiting for song to finish");
        let mut api_url = Url::parse(API_URL).expect("Invalid API URL");
        let download_id = format!("{download_id}");
        api_url.query_pairs_mut().append_pair("id", &download_id);

        for _ in 0..300 {
            let resp = Client::base()
                .map_err(MusicError::Client)?
                .get(api_url.as_str())
                .timeout(Duration::from_secs(5))
                .send()
                .await?
                .error_for_status()?
                .json::<YamsStatusResponse>()
                .await?;

            trace!(id = resp.id, status = ?resp.status, ?resp, "Song download status");

            if let Some(err) = resp.error {
                return Err(MusicError::ProviderReported(err));
            }

            if let Some(url) = resp.url {
                return Ok(url);
            }

            tokio::time::sleep(Duration::from_secs(1)).await;
        }

        Err(MusicError::DownloadTimedOut)
    }
}

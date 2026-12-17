use std::sync::LazyLock;

use app_requests::{Client, ClientError, UrlWithMeta, reqwest};
use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::{debug, trace};
use url::Url;

use super::twitter::Twitter;
use crate::{
    ActionCtx,
    downloaders::handlers::{generic::Generic, yt_dlp::YtDlp},
    extractors::{ExtractInfoRequest, ExtractedInfo, ExtractedUrlInfo, Extractor},
    handler::{HandlerError, HandlerMeta},
};

#[derive(Debug, Default, Clone)]
pub struct Bsky;

#[derive(Debug, Error)]
pub enum BskyError {
    #[error("Invalid bsky post url")]
    InvalidPostUrl,
    #[error("Invalid bsky post url. No post id")]
    NoPostId,
    #[error("Invalid bsky post url. No username")]
    NoUsername,
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("Failed to get bsky media urls for post url. Error: {0}")]
    Request(#[source] reqwest::Error),
    #[error("Failed to parse bsky media urls for post url. Error: {0}")]
    Parse(#[source] reqwest::Error),
}

impl HandlerError for BskyError {}

impl HandlerMeta for Bsky {
    const NAME: &'static str = "Bsky";

    fn description(&self) -> &'static str {
        "Downloads images and videos from BlueSky and screenshots the post itself."
    }
}

impl Extractor for Bsky {
    type Error = BskyError;

    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool {
        Self::is_post_url(&request.url)
    }

    async fn extract_info(
        &self,
        ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, Self::Error> {
        let mut urls = Self::media_urls(&request.url).await?;

        urls.push(Twitter.screenshot_tweet_url_info(ctx, &request.url));

        Ok(ExtractedInfo::from_urls(request, urls))
    }
}

impl Bsky {
    #[tracing::instrument(skip(post_url), fields(post_url = %post_url.as_str()))]
    pub async fn media_urls(post_url: &Url) -> Result<Vec<ExtractedUrlInfo>, BskyError> {
        debug!("Getting bsky media urls for post url");

        let Some(parts) = BSKY_PATH_MATCHER.captures(post_url.path()) else {
            return Err(BskyError::InvalidPostUrl);
        };

        let Some(post_id) = parts.name("postId").map(|x| x.as_str()) else {
            return Err(BskyError::NoPostId);
        };

        let Some(username) = parts.name("username").map(|x| x.as_str()) else {
            return Err(BskyError::NoUsername);
        };

        trace!(?username, ?post_id, "Got bsky post id and user");

        let atproto_url = format!("at://{username}/app.bsky.feed.post/{post_id}");

        let api_url = {
            let mut url =
                Url::parse("https://public.api.bsky.app/xrpc/app.bsky.feed.getPostThread")
                    .expect("Invalid URL");

            url.query_pairs_mut()
                .extend_pairs([("uri", atproto_url.as_str())]);

            url
        };

        trace!(?api_url, "Got bsky api url");

        let resp = Client::base()?
            .get(api_url)
            .send()
            .await
            .map_err(BskyError::Request)?
            .error_for_status()
            .map_err(BskyError::Request)?
            .json::<GetPostThreadResponse>()
            .await
            .map_err(BskyError::Parse)?;

        trace!(?resp, "Got response from bsky api");

        let media = resp.media();

        trace!(?media, "Got media from post");

        Ok(media)
    }
}

static BSKY_PATH_MATCHER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\/profile\/(?<username>[^/]+)\/post\/(?<postId>[a-zA-Z0-9]+)")
        .expect("Failed to compile regex")
});

impl Bsky {
    #[must_use]
    pub fn is_post_url(url: &Url) -> bool {
        let Some(domain) = url.domain() else {
            return false;
        };

        if domain != "bsky.app" {
            return false;
        }

        let path = url.path();

        BSKY_PATH_MATCHER.is_match(path)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GetPostThreadResponse {
    thread: GetPostThreadResponseThread,
}
impl GetPostThreadResponse {
    pub fn media(&self) -> Vec<ExtractedUrlInfo> {
        match &self.thread {
            GetPostThreadResponseThread::ThreadViewPost(view) => view.post.media(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "$type")]
enum GetPostThreadResponseThread {
    #[serde(rename = "app.bsky.feed.defs#threadViewPost")]
    ThreadViewPost(ThreadViewPost),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadViewPost {
    post: PostView,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostView {
    uri: String,
    cid: String,
    author: ProfileViewBasic,
    embed: Option<PostViewEmbed>,
    indexed_at: String,
}
impl PostView {
    pub fn media(&self) -> Vec<ExtractedUrlInfo> {
        match &self.embed {
            Some(PostViewEmbed::RecordWithMedia(embed)) => embed.media.media(),
            Some(PostViewEmbed::Media(media)) => media.media(),
            Some(PostViewEmbed::Record(..)) | None => vec![],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileViewBasic {
    did: String,
    handle: String,
    display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "$type")]
enum PostMedia {
    #[serde(rename = "app.bsky.embed.images#view")]
    Images(ImagesView),
    #[serde(rename = "app.bsky.embed.video#view")]
    Video(VideoView),
    #[serde(rename = "app.bsky.embed.external#view")]
    External(ExternalView),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImagesView {
    images: Vec<ViewImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoView {
    cid: String,
    playlist: String,
    thumbnail: Option<String>,
    alt: Option<String>,
    aspect_ratio: Option<AspectRatio>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExternalView {
    external: ViewExternal,
}
impl PostMedia {
    pub fn media(&self) -> Vec<ExtractedUrlInfo> {
        match self {
            Self::Images(view) => view
                .images
                .iter()
                .filter_map(|x| {
                    Some(
                        ExtractedUrlInfo::new(UrlWithMeta::from_url_str(&x.fullsize).ok()?)
                            .with_preferred_downloader(Some(Generic)),
                    )
                })
                .collect(),
            Self::Video(view) => UrlWithMeta::from_url_str(view.playlist.as_str())
                .ok()
                .map_or_default(|url| {
                    vec![ExtractedUrlInfo::new(url).with_preferred_downloader(Some(YtDlp))]
                }),
            Self::External { .. } => vec![],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum PostViewEmbed {
    Media(PostMedia),
    Record(RecordEmbed),
    RecordWithMedia(RecordWithMediaEmbed),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecordEmbed {
    record: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecordWithMediaEmbed {
    record: serde_json::Value,
    media: PostMedia,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AspectRatio {
    width: f64,
    height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ViewImage {
    thumb: String,
    fullsize: String,
    alt: String,
    aspect_ratio: Option<AspectRatio>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ViewExternal {
    uri: String,
    title: String,
    description: String,
    thumb: Option<String>,
}

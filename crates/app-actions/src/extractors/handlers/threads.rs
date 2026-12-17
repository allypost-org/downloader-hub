use std::sync::LazyLock;

use app_helpers::tree_yielder::TreeYielder;
use app_requests::{Client, ClientError, reqwest};
use http::{HeaderName, HeaderValue};
use regex::Regex;
use scraper::{Html, Selector};
use thiserror::Error;
use tracing::trace;
use url::Url;

use crate::{
    ActionCtx,
    extractors::{ExtractInfoRequest, ExtractedInfo, Extractor},
    handler::{HandlerError, HandlerMeta},
};

#[derive(Debug, Default, Clone)]
pub struct Threads;

#[derive(Debug, Error)]
pub enum ThreadsError {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("Failed to send request: {0:?}")]
    Send(#[source] reqwest::Error),
    #[error("Got error for status: {0:?}")]
    Status(#[source] reqwest::Error),
    #[error("Failed to get text from response: {0:?}")]
    Body(#[source] reqwest::Error),
    #[error("Failed to find script with type application/json and containing mp4")]
    NoPageData,
    #[error("Failed to deserialize page data: {0:?}")]
    DeserializePageData(#[source] serde_json::Error),
    #[error("Failed to find media object inside page data")]
    NoMediaObject,
    #[error("Failed to deserialize media object: {0:?}")]
    DeserializeMedia(#[source] serde_json::Error),
    #[error("No media urls found in media object")]
    NoMediaUrls,
}

impl HandlerError for ThreadsError {}

impl HandlerMeta for Threads {
    const NAME: &'static str = "Threads";

    fn description(&self) -> &'static str {
        "Gets media from Threads posts"
    }
}

impl Extractor for Threads {
    type Error = ThreadsError;

    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool {
        static POST_REGEX: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^/@(?<username>[^/]+)/post/(?<post_id>[a-zA-Z0-9_-]+)$")
                .expect("Failed to compile regex")
        });

        request
            .url
            .host_str()
            .is_some_and(|x| matches!(x, "threads.com" | "www.threads.com"))
            && POST_REGEX.is_match(request.url.path())
    }

    async fn extract_info(
        &self,
        _ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, Self::Error> {
        let url = {
            let mut url = request.url.clone();
            url.query_pairs_mut().clear();
            url
        };

        trace!(url = ?url.as_str(), "Getting threads post");

        let req = {
            let headers = [
                (
                    "User-Agent",
                    "Mozilla/5.0 (X11; Linux x86_64; rv:148.0) Gecko/20100101 Firefox/148.0",
                ),
                (
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                ),
                ("Accept-Language", "en-US,en;q=0.9,hr;q=0.8"),
                ("Accept-Encoding", "gzip, deflate, br"),
                ("DNT", "1"),
                ("Sec-GPC", "1"),
                ("Connection", "close"),
                ("Upgrade-Insecure-Requests", "1"),
                ("Sec-Fetch-Dest", "document"),
                ("Sec-Fetch-Mode", "navigate"),
                ("Sec-Fetch-Site", "none"),
                ("Sec-Fetch-User", "?1"),
                ("Priority", "u=0, i"),
                ("Pragma", "no-cache"),
                ("Cache-Control", "no-cache"),
            ]
            .into_iter()
            .map(|(k, v): (&str, &str)| {
                (
                    k.parse::<HeaderName>()
                        .expect("Failed to parse header name"),
                    v.parse::<HeaderValue>()
                        .expect("Failed to parse header value"),
                )
            })
            .collect();

            Client::base()
                .map_err(ThreadsError::from)?
                .get(url)
                .headers(headers)
        };

        trace!(?req, "Sending request to threads");

        let resp = req.send().await.map_err(ThreadsError::Send)?;

        trace!(?resp, "Got response from threads");

        let resp = resp.error_for_status().map_err(ThreadsError::Status)?;

        let html = resp.text().await.map_err(ThreadsError::Body)?;

        trace!(len = html.len(), "Got html from threads");

        let dom = Html::parse_document(&html);

        trace!("Parsed html from threads");

        let page_data_raw = dom
            .select(&Selector::parse("script").expect("Invalid selector"))
            .find_map(|x| {
                if x.value().attr("type")? != "application/json" {
                    return None;
                }

                let text = x.text().collect::<String>();

                if !text.contains("mp4") {
                    return None;
                }

                Some(text)
            })
            .ok_or(ThreadsError::NoPageData)?;

        trace!(len = page_data_raw.len(), "Got page data from threads");

        let page_data = serde_json::from_str::<serde_json::Value>(&page_data_raw)
            .map_err(ThreadsError::DeserializePageData)?;

        trace!("Deserialized page data from threads");

        // Find the first object whose `result` object contains a `data` key
        let yielder = TreeYielder::new(|v| {
            let Some(obj) = v.as_object() else {
                return false;
            };
            let Some(result) = obj.get("result") else {
                return false;
            };
            let Some(result) = result.as_object() else {
                return false;
            };

            result.contains_key("data")
        });

        let media_result = yielder
            .find_first(&page_data)
            .ok_or(ThreadsError::NoMediaObject)?;

        trace!("Found tentative media object in page data");

        let obj = media_result
            .as_object()
            .and_then(|x| {
                x.get("result")?
                    .as_object()?
                    .get("data")?
                    .as_object()?
                    .get("media")
            })
            .ok_or(ThreadsError::NoMediaObject)?;

        trace!("Found actual media object inside page data");

        let obj = serde_json::from_value::<InstagramPost>(obj.clone())
            .map_err(ThreadsError::DeserializeMedia)?;

        trace!(?obj, "Deserialized media object");

        let media_urls = obj.media_urls().ok_or(ThreadsError::NoMediaUrls)?;

        trace!(?media_urls, "Found media urls in media object");

        Ok(ExtractedInfo::from_urls(request, media_urls))
    }
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct InstagramPost {
    #[serde(alias = "carousel_media")]
    pub carousel_media: Option<Vec<InstagramMedia>>,
    #[serde(alias = "image_versions2")]
    pub image: Option<InstagramImageV2>,
    #[serde(alias = "video_versions")]
    pub video: Option<InstagramVideo>,
}
impl InstagramPost {
    pub fn media_urls(&self) -> Option<Vec<Url>> {
        if let Some(video) = self.video.as_ref()
            && let Some(video_url) = video.media_url()
        {
            return Some(vec![video_url]);
        }

        if let Some(carousel_media) = self.carousel_media.as_ref() {
            return Some(
                carousel_media
                    .iter()
                    .filter_map(InstagramMedia::media_url)
                    .collect(),
            );
        }

        if let Some(image) = self.image.as_ref()
            && let Some(image_url) = image.media_url()
        {
            return Some(vec![image_url]);
        }

        None
    }
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstagramVideo(Vec<InstagramVideoVersion>);
impl InstagramVideo {
    #[must_use]
    pub fn media_url(&self) -> Option<Url> {
        self.0.first().map(|x| x.url.clone())
    }
}

#[derive(derive_more::Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct InstagramVideoVersion {
    pub height: Option<f64>,
    pub width: Option<f64>,
    #[serde(alias = "type")]
    pub ty: u32,
    #[debug("{:?}", url.as_str())]
    pub url: Url,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct InstagramMedia {
    pub id: String,
    #[serde(alias = "image_versions2")]
    pub image: InstagramImageV2,
}
impl InstagramMedia {
    pub fn media_url(&self) -> Option<Url> {
        self.image.media_url()
    }
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
struct InstagramImageV2 {
    pub candidates: Vec<InstagramImageV2Candidate>,
}
impl InstagramImageV2 {
    pub fn media_url(&self) -> Option<Url> {
        self.candidates.first().map(|x| x.url.clone())
    }
}

#[derive(derive_more::Debug, Clone, serde::Deserialize, serde::Serialize)]
struct InstagramImageV2Candidate {
    pub height: f64,
    pub width: f64,
    #[debug("{:?}", url.as_str())]
    pub url: Url,
}

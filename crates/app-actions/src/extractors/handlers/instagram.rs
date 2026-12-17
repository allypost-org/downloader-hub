use std::{result::Result, sync::LazyLock, time::Duration};

use app_requests::{Client, ClientError, reqwest};
use http::{StatusCode, header};
use regex::Regex;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::{debug, trace};
use url::Url;

use crate::{
    ActionCtx,
    extractors::{ExtractInfoRequest, ExtractedInfo, Extractor},
    handler::{HandlerError, HandlerMeta},
};

#[derive(Debug, Default, Clone)]
pub struct Instagram;

#[derive(Debug, Error)]
pub enum InstagramError {
    #[error(
        "Failed to get media urls from post after 3 attempts. Post is probably age restricted or \
         we hit a rate limit."
    )]
    RetriesExhausted,
    #[error("Failed to create client: {0:?}")]
    CreateClient(#[source] ClientError),
    #[error("Failed to send request: {0:?}")]
    Send(#[source] reqwest::Error),
    #[error(
        "Instagram returned 403. This usually means that the request is being rate limited. Try \
         again later."
    )]
    RateLimited,
    #[error(
        "Instagram returned redirect ({0:?}). This usually means that the post is not available \
         (private, deleted, etc.)."
    )]
    Redirect(StatusCode),
    #[error("Failed to get response: {0:?}")]
    Status(StatusCode),
    #[error("Failed to get response text: {0:?}")]
    Body(#[source] reqwest::Error),
    #[error("Instagram authed extraction crashed: {0:?}")]
    AuthedExtractTask(#[source] tokio::task::JoinError),
    #[error("Instagram extraction crashed: {0:?}")]
    ExtractTask(#[source] tokio::task::JoinError),
    #[error("Could not find canonical URL in the page")]
    NoCanonicalUrl,
    #[error("Canonical URL element doesn't have required attribute (`html`)")]
    CanonicalUrlNoHref,
    #[error("Could not match canonical URL `{0:?}` to a known Instagram URL")]
    UnknownCanonicalUrl(String),
    #[error("`post_id` variable missing from regex!!!")]
    NoPostIdCapture,
}

impl HandlerError for InstagramError {}

impl HandlerMeta for Instagram {
    const NAME: &'static str = "Instagram";

    fn description(&self) -> &'static str {
        "Get images and videos from Instagram posts"
    }
}

impl Extractor for Instagram {
    type Error = InstagramError;

    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool {
        Self::is_post_url(&request.url)
    }

    async fn extract_info(
        &self,
        ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, Self::Error> {
        let cookie = request
            .headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok());

        for i in 0_u32..3 {
            match get_media_urls(ctx, request.url.as_str(), cookie).await? {
                Some(media_urls) => return Ok(ExtractedInfo::from_urls(request, media_urls)),
                None => {
                    let delay = Duration::from_secs(2_u64.pow(i));
                    debug!(
                        ?i,
                        ?delay,
                        "Failed to get media urls from post, retrying after delay",
                    );
                    tokio::time::sleep(delay).await;
                }
            }
        }

        Err(InstagramError::RetriesExhausted)
    }
}

static URL_MATCH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https?://(www\.)?instagram\.com/(p|reels?)/(?P<post_id>[^/?]+)")
        .expect("Invalid regex")
});

impl Instagram {
    pub fn is_post_url(url: &Url) -> bool {
        URL_MATCH.is_match(url.as_str())
    }
}

async fn get_media_urls(
    ctx: &ActionCtx,
    url: &str,
    cookie: Option<&str>,
) -> Result<Option<Vec<Url>>, InstagramError> {
    if let Some(cookie) = cookie {
        match get_media_urls_authed(ctx, url, AuthCookie(cookie)).await {
            Ok(Some(urls)) => return Ok(Some(urls)),
            Ok(None) => debug!("Authed fetch returned no media; falling back to anonymous"),
            Err(e) => debug!(?e, "Authed extraction failed; falling back to anonymous"),
        }
    }
    get_media_urls_anonymous(ctx, url).await
}

#[derive(Clone, Copy)]
struct AuthCookie<'a>(&'a str);

#[tracing::instrument(skip_all, fields(url = %url))]
async fn get_media_urls_authed(
    ctx: &ActionCtx,
    url: &str,
    cookie: AuthCookie<'_>,
) -> Result<Option<Vec<Url>>, InstagramError> {
    trace!("Fetching instagram media URLs from post (authed)");

    let client = Client::sneaky().map_err(InstagramError::CreateClient)?;

    let resp = client
        .get(url)
        .header(header::USER_AGENT, ctx.request.user_agent.as_str())
        .header(header::COOKIE, cookie.0)
        .send()
        .await
        .map_err(InstagramError::Send)?;

    if !resp.status().is_success() {
        return Err(InstagramError::Status(resp.status()));
    }

    let resp_html = resp.text().await.map_err(InstagramError::Body)?;

    let info = tokio::task::spawn_blocking(move || extract_info_from_html_authed(&resp_html))
        .await
        .map_err(InstagramError::AuthedExtractTask)?;

    Ok(info)
}

fn shortcode_from_html(html: &Html) -> Result<String, InstagramError> {
    static CANONICAL: LazyLock<Selector> =
        LazyLock::new(|| Selector::parse("link[rel=\"canonical\"]").expect("invalid selector"));

    let link = html
        .select(&CANONICAL)
        .next()
        .ok_or(InstagramError::NoCanonicalUrl)?
        .attr("href")
        .ok_or(InstagramError::CanonicalUrlNoHref)?;

    let shortcode = URL_MATCH
        .captures(link)
        .ok_or_else(|| InstagramError::UnknownCanonicalUrl(link.to_string()))?
        .name("post_id")
        .ok_or(InstagramError::NoPostIdCapture)?
        .as_str()
        .to_string();

    Ok(shortcode)
}

#[tracing::instrument(skip_all, fields(url = %url))]
async fn get_media_urls_anonymous(
    ctx: &ActionCtx,
    url: &str,
) -> Result<Option<Vec<Url>>, InstagramError> {
    trace!("Fetching instagram media URLs from post");

    let client = Client::sneaky().map_err(InstagramError::CreateClient)?;

    let resp = client
        .get(url)
        .header(header::USER_AGENT, ctx.request.user_agent.as_str())
        .send()
        .await
        .map_err(InstagramError::Send)?;

    trace!(?resp, "Got response from post");

    if resp.status() == StatusCode::FORBIDDEN {
        return Err(InstagramError::RateLimited);
    }

    if resp.status().is_redirection() {
        return Err(InstagramError::Redirect(resp.status()));
    }

    if !resp.status().is_success() {
        return Err(InstagramError::Status(resp.status()));
    }

    debug!("Got successful response from post, extracting info");

    let resp_html = resp.text().await.map_err(InstagramError::Body)?;

    trace!(len = resp_html.len(), "Got response text from post");

    let info = tokio::task::spawn_blocking(move || extract_info_from_html(&resp_html))
        .await
        .map_err(InstagramError::ExtractTask)?;

    trace!(?info, "Extracted info from post");

    let Some(info) = info else {
        return Ok(None);
    };

    let urls = info.media_urls();

    debug!(?urls, "Found media urls in post");

    Ok(Some(urls))
}

#[derive(Debug)]
struct InstagramStreamCacheWithShortcode {
    info: InstagramStreamCache,
    shortcode: Option<String>,
}
impl InstagramStreamCacheWithShortcode {
    pub fn media_urls(&self) -> Vec<Url> {
        self.info.media_urls(self.shortcode.as_deref())
    }
}

#[derive(Debug, Deserialize)]
enum InstagramStreamCache {
    #[serde(rename = "xig_polaris_media")]
    Media(MediaCacheEntry),
    #[serde(rename = "xdt_api__v1__clips__clips_on_logged_out_connection_v2")]
    Clip(ClipEntries),
    #[serde(rename = "xig_logged_out_reels_feed")]
    LoggedOutReels(LoggedOutReelEntries),
}

#[derive(Debug, Deserialize)]
struct MediaCacheEntry {
    #[serde(rename = "if_not_gated_logged_out")]
    resource: InstagramMedia,
}

#[derive(Debug, Deserialize)]
struct ClipEntries {
    edges: Vec<ClipEdge>,
}

#[derive(Debug, Deserialize)]
struct LoggedOutReelEntries {
    edges: Vec<LoggedOutReelEdge>,
}

impl InstagramStreamCache {
    fn media_urls(&self, shortcode: Option<&str>) -> Vec<Url> {
        match self {
            Self::Media(entry) => entry.resource.media_urls(),
            Self::Clip(edges) => edges
                .edges
                .iter()
                .flat_map(|x| x.node.media_urls())
                .collect(),
            Self::LoggedOutReels(edges) => {
                let edge = {
                    let mut iter = edges.edges.iter();
                    if let Some(shortcode) = shortcode {
                        iter.find(|edge| {
                            edge.node.get("code").and_then(serde_json::Value::as_str)
                                == Some(shortcode)
                        })
                    } else {
                        iter.next()
                    }
                };

                edge.and_then(|edge| {
                    serde_json::from_value::<InstagramMedia>(edge.node.clone()).ok()
                })
                .map_or_else(Vec::new, |media| media.media_urls())
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct ClipEdge {
    node: InstagramMedia,
}

#[derive(Debug, Deserialize)]
struct LoggedOutReelEdge {
    node: serde_json::Value,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "__typename")]
#[expect(clippy::enum_variant_names)]
enum InstagramMedia {
    XIGPolarisCarouselMedia(CarouselMedia),
    #[serde(alias = "XDTMediaDict")]
    XIGPolarisVideoMedia(InstagramOrderedSimpleUrlList),
    XIGPolarisImageMedia(ImageVersions),
    XDTClipsItemDict(ClipsItemMedia),
}

#[derive(Debug, Serialize, Deserialize)]
struct CarouselMedia {
    carousel_media: Vec<InstagramMedia>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ImageVersions {
    #[serde(alias = "image_versions2")]
    list: InstagramOrderedSimpleUrlList,
}

#[derive(Debug, Serialize, Deserialize)]
struct ClipsItemMedia {
    media: Box<InstagramMedia>,
}

impl InstagramMedia {
    fn media_urls(&self) -> Vec<Url> {
        match self {
            Self::XIGPolarisCarouselMedia(media) => media
                .carousel_media
                .iter()
                .flat_map(Self::media_urls)
                .collect(),
            Self::XIGPolarisImageMedia(versions) => {
                versions.list.media_url().map_or_else(Vec::new, |x| vec![x])
            }
            Self::XIGPolarisVideoMedia(versions) => {
                versions.media_url().map_or_else(Vec::new, |x| vec![x])
            }
            Self::XDTClipsItemDict(item) => item.media.media_urls(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct InstagramOrderedSimpleUrlList {
    #[serde(alias = "candidates", alias = "video_versions")]
    urls: Vec<InstagramSimpleUrl>,
}
impl InstagramOrderedSimpleUrlList {
    fn media_url(&self) -> Option<Url> {
        self.urls.first().map(|x| x.url.clone())
    }
}

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct InstagramSimpleUrl {
    #[debug("{:?}", url.as_str())]
    url: Url,
}

fn extract_info_from_html(html: &str) -> Option<InstagramStreamCacheWithShortcode> {
    let html = Html::parse_document(html);

    let info = html
        .select(&Selector::parse("script").expect("Invalid selector"))
        .filter_map(|x| {
            let text = x.text().collect::<String>();

            if !text.contains("RelayPrefetchedStreamCache") {
                return None;
            }

            Some(text)
        })
        .find_map(|script_data| {
            let val = serde_json::from_str::<serde_json::Value>(&script_data).ok()?;
            let val = find_stream_cache(val)?;

            serde_json::from_value::<InstagramStreamCache>(val).ok()
        })?;

    let shortcode = shortcode_from_html(&html).ok();

    Some(InstagramStreamCacheWithShortcode { info, shortcode })
}

fn find_stream_cache(val: serde_json::Value) -> Option<serde_json::Value> {
    match val {
        serde_json::Value::Object(obj) => {
            for val in obj.into_values() {
                if let Some(x) = find_stream_cache(val) {
                    return Some(x);
                }
            }
        }
        serde_json::Value::Array(mut arr) => {
            if arr.len() == 4
                && arr[0] == "RelayPrefetchedStreamCache"
                && let serde_json::Value::Array(mut val) = arr.remove(3)
                && val.len() >= 2
                && let serde_json::Value::Object(mut val) = val.remove(1)
                && let Some(serde_json::Value::Object(mut val)) = val.remove("__bbox")
                && let Some(serde_json::Value::Object(mut val)) = val.remove("result")
                && let Some(val) = val.remove("data")
            {
                return Some(val);
            }

            for item in arr {
                if let Some(x) = find_stream_cache(item) {
                    return Some(x);
                }
            }
        }
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {}
    }

    None
}

fn extract_info_from_html_authed(html: &str) -> Option<Vec<Url>> {
    let html = Html::parse_document(html);
    let shortcode = shortcode_from_html(&html).ok()?;

    html.select(&Selector::parse("script").expect("Invalid selector"))
        .filter_map(|x| {
            let text = x.text().collect::<String>();
            if !text.contains(&shortcode) {
                return None;
            }
            Some(text)
        })
        .find_map(|script| {
            let val = serde_json::from_str::<serde_json::Value>(&script).ok()?;
            find_media_for_code(&val, &shortcode)
        })
}

fn find_media_for_code(val: &serde_json::Value, code: &str) -> Option<Vec<Url>> {
    if let Some(c) = val.get("code").and_then(|v| v.as_str())
        && c == code
        && let Some(urls) = media_urls_from_container(val)
    {
        return Some(urls);
    }
    match val {
        serde_json::Value::Object(obj) => {
            for v in obj.values() {
                if let Some(found) = find_media_for_code(v, code) {
                    return Some(found);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_media_for_code(v, code) {
                    return Some(found);
                }
            }
        }
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {}
    }
    None
}

fn media_urls_from_container(media: &serde_json::Value) -> Option<Vec<Url>> {
    let mut urls = Vec::new();
    if let Some(items) = media.get("carousel_media").and_then(|v| v.as_array()) {
        for item in items {
            if let Some(url) = best_media_url(item) {
                urls.push(url);
            }
        }
    }
    if urls.is_empty()
        && let Some(url) = best_media_url(media)
    {
        urls.push(url);
    }
    if urls.is_empty() { None } else { Some(urls) }
}

fn best_media_url(media: &serde_json::Value) -> Option<Url> {
    let url = media
        .get("video_versions")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|v| v.get("url"))
        .and_then(|u| u.as_str())
        .or_else(|| {
            media
                .get("image_versions2")
                .and_then(|v| v.get("candidates"))
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
                .and_then(|v| v.get("url"))
                .and_then(|u| u.as_str())
        });
    url.and_then(|s| Url::parse(s).ok())
}

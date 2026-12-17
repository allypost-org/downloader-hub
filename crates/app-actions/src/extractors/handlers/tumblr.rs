use std::sync::LazyLock;

use app_requests::{ClientError, UrlWithMeta, reqwest};
use regex::Regex;
use scraper::{Html, Selector};
use thiserror::Error;
use url::Url;

use super::twitter::Twitter;
use crate::{
    ActionCtx,
    downloaders::handlers::generic::Generic,
    extractors::{ExtractInfoRequest, ExtractedInfo, ExtractedUrlInfo, Extractor},
    handler::{HandlerError, HandlerMeta},
};

#[derive(Debug, Default, Clone)]
pub struct Tumblr;

#[derive(Debug, Error)]
pub enum TumblrError {
    #[error("Failed to create client: {0}")]
    CreateClient(#[source] ClientError),
    #[error("Failed to get tumblr post: {0}")]
    Send(#[source] reqwest::Error),
    #[error("Got non-200 status code from tumblr: {0}")]
    Status(#[source] reqwest::Error),
    #[error("Failed to get html from tumblr: {0}")]
    Body(#[source] reqwest::Error),
    #[error("Post media extraction crashed: {0}")]
    ExtractTask(#[source] tokio::task::JoinError),
    #[error("Failed to find post in html")]
    NoPost,
}

impl HandlerError for TumblrError {}

impl HandlerMeta for Tumblr {
    const NAME: &'static str = "Tumblr";

    fn description(&self) -> &'static str {
        "Downloads images and videos from Tumblr and screenshots the post itself."
    }
}

impl Extractor for Tumblr {
    type Error = TumblrError;

    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool {
        Self::is_post_url(&request.url)
    }

    async fn extract_info(
        &self,
        ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, Self::Error> {
        let mut info = ExtractedInfo::from_url(
            request,
            Twitter.screenshot_tweet_url_info(ctx, &request.url),
        );

        if let Ok(post_media) = Self::fetch_post_media(&request.url).await {
            info = info.with_urls(post_media);
        }

        Ok(info)
    }
}

static DOMAIN_MATCH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?P<subdomain>[^\-][a-zA-Z0-9\-]{0,30}[^\-])\.)?tumblr\.com")
        .expect("Invalid regex")
});

impl Tumblr {
    pub fn is_post_url(url: &Url) -> bool {
        let Some(domain) = url.domain() else {
            return false;
        };

        DOMAIN_MATCH.is_match(domain)
    }
}

impl Tumblr {
    pub async fn fetch_post_media(url: &Url) -> Result<Vec<ExtractedUrlInfo>, TumblrError> {
        let html = app_requests::Client::base()
            .map_err(TumblrError::CreateClient)?
            .get(url.clone())
            .send()
            .await
            .map_err(TumblrError::Send)?
            .error_for_status()
            .map_err(TumblrError::Status)?
            .text()
            .await
            .map_err(TumblrError::Body)?;

        tokio::task::spawn_blocking(move || Self::extract_post_media(&html))
            .await
            .map_err(TumblrError::ExtractTask)?
    }

    pub fn extract_post_media(html: &str) -> Result<Vec<ExtractedUrlInfo>, TumblrError> {
        let html = Html::parse_document(html);

        let el_post = html
            .select(&Selector::parse("article").expect("Invalid selector"))
            .next()
            .ok_or(TumblrError::NoPost)?;

        let post_media = el_post
            .select(
                &Selector::parse(
                    "video > source, figure:not([aria-label=\"Avatar\"]) img:first-child",
                )
                .expect("Invalid selector"),
            )
            .filter_map(|el| {
                if let Some(src) = el.value().attr("src") {
                    return UrlWithMeta::from_url_str(src)
                        .ok()
                        .map(ExtractedUrlInfo::new);
                }

                if let Some(srcset) = el.value().attr("srcset") {
                    let mut src_list = srcset
                        .split(',')
                        .map(str::trim)
                        .filter_map(|x| x.split_once(' '))
                        .map(|(url, resolution)| {
                            (
                                resolution[..resolution.len() - 1]
                                    .parse::<f64>()
                                    .unwrap_or(0.0),
                                url,
                            )
                        })
                        .collect::<Vec<_>>();

                    src_list.sort_by(|lt, gt| {
                        gt.0.partial_cmp(&lt.0).unwrap_or(std::cmp::Ordering::Equal)
                    });

                    if let Some(best_src) = src_list.first().map(|(_res, url)| url.to_string()) {
                        return UrlWithMeta::from_url_str(&best_src)
                            .ok()
                            .map(ExtractedUrlInfo::new);
                    }
                }

                None
            })
            .map(|x| {
                x.with_preferred_downloader(Some(Generic))
                    .with_header("Accept", "image/*, video/*, image/webp")
            })
            .collect::<Vec<_>>();

        Ok(post_media)
    }
}

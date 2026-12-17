use std::sync::LazyLock;

use error::{ActivityPubError, NoHandlerForSoftware};
use node_info::{NodeInfo, fetch_node_info};
use tracing::{debug, trace, warn};

use crate::{
    ActionCtx,
    extractors::{ExtractInfoRequest, ExtractedInfo, ExtractedUrlInfo, Extractor},
    handler::HandlerMeta,
};

pub mod error;
pub mod mastodon;
pub mod misskey;
pub mod node_info;

#[derive(Debug, Default, Clone)]
pub struct ActivityPub;

impl HandlerMeta for ActivityPub {
    const NAME: &'static str = "ActivityPub";

    fn description(&self) -> &'static str {
        "Gets image and video URLS from many ActivityPub instances. Also screenshots the post."
    }
}

impl Extractor for ActivityPub {
    type Error = ActivityPubError;

    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool {
        let url = request.url.to_string();
        let Ok(info) = fetch_node_info(&url).await else {
            return false;
        };

        HANDLERS
            .iter()
            .any(|handler| handler.can_handle(&info, &url))
    }

    async fn extract_info(
        &self,
        ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, Self::Error> {
        let mut maybe_post_url = request.url.to_string();
        let mut seen_urls = vec![];

        'outer: while seen_urls.len() < 10 {
            debug!(url = ?maybe_post_url, "Handling URL");
            if seen_urls.contains(&maybe_post_url) {
                return Err(ActivityPubError::UrlLoop(seen_urls.join(" -> ")));
            }
            seen_urls.push(maybe_post_url.clone());

            let info = fetch_node_info(&maybe_post_url).await?;
            trace!(?info, "Got node info");

            for handler in HANDLERS.iter() {
                if !handler.can_handle(&info, &maybe_post_url) {
                    continue;
                }

                trace!(?handler, "Handling with handler");

                let result = match handler.handle(ctx, &info, &maybe_post_url).await {
                    Ok(result) => result,
                    Err(e) => {
                        warn!(?e, "Failed to handle URL");
                        continue;
                    }
                };

                trace!(?result, "Got result");

                match result {
                    HandleResult::Handled(urls) => {
                        trace!(?urls, "Got URLs");
                        return Ok(ExtractedInfo::from_urls(request, urls));
                    }
                    HandleResult::Delegated(delegation) => {
                        debug!(url = ?delegation.url, "Delegating to another handler");
                        maybe_post_url = delegation.url;
                        continue 'outer;
                    }
                }
            }

            return Err(ActivityPubError::NoHandlerForSoftware(
                NoHandlerForSoftware {
                    url: maybe_post_url,
                    software: info.software.name,
                    version: info.software.version,
                },
            ));
        }

        Err(ActivityPubError::NoHandler(maybe_post_url))
    }
}

static HANDLERS: LazyLock<Vec<Box<dyn APResolver>>> = LazyLock::new(handlers);

#[async_trait::async_trait]
trait APResolver: std::fmt::Debug + Send + Sync {
    fn can_handle(&self, info: &NodeInfo, url: &str) -> bool;

    async fn handle(
        &self,
        ctx: &ActionCtx,
        info: &NodeInfo,
        url: &str,
    ) -> Result<HandleResult, ActivityPubError>;
}

#[derive(Debug)]
enum HandleResult {
    Handled(Vec<ExtractedUrlInfo>),
    Delegated(Delegation),
}

#[derive(Debug)]
struct Delegation {
    url: String,
}

fn handlers() -> Vec<Box<dyn APResolver>> {
    vec![Box::new(mastodon::Mastodon), Box::new(misskey::Misskey)]
}

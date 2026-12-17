use std::sync::LazyLock;

use node_info::{NodeInfo, fetch_node_info};
use serde::{Deserialize, Serialize};
use tracing::{debug, trace, warn};

use super::{ExtractInfoRequest, ExtractedInfo, Extractor, ExtractorError};
use crate::{
    ActionCtx,
    extractors::{ActivityPubError, ExtractedUrlInfo, NoHandlerForSoftware},
};

pub mod mastodon;
pub mod misskey;
pub mod node_info;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ActivityPub;

#[async_trait::async_trait]
#[typetag::serde]
impl Extractor for ActivityPub {
    fn description(&self) -> &'static str {
        "Gets image and video URLS from many ActivityPub instances. Also screenshots the post."
    }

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
    ) -> Result<ExtractedInfo, ExtractorError> {
        let mut maybe_post_url = request.url.to_string();
        let mut seen_urls = vec![];

        'outer: while seen_urls.len() < 10 {
            debug!(url = ?maybe_post_url, "Handling URL");
            if seen_urls.contains(&maybe_post_url) {
                return Err(ActivityPubError::UrlLoop(seen_urls.join(" -> ")).into());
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

            return Err(
                ActivityPubError::NoHandlerForSoftware(NoHandlerForSoftware {
                    url: maybe_post_url,
                    software: info.software.name,
                    version: info.software.version,
                })
                .into(),
            );
        }

        Err(ActivityPubError::NoHandler(maybe_post_url).into())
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

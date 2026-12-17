use std::iter::Iterator;

use app_requests::Client;
use serde::Deserialize;
use tracing::{debug, trace};
use url::Url;

use super::{HandleResult, node_info::NodeInfo};
use crate::{
    ActionCtx,
    extractors::{
        ExtractedUrlInfo,
        handlers::{activity_pub::error::ActivityPubError, twitter::Twitter},
    },
};

#[derive(Debug)]
pub struct Mastodon;

#[async_trait::async_trait]
impl super::APResolver for Mastodon {
    fn can_handle(&self, info: &NodeInfo, _url: &str) -> bool {
        matches!(info.software.name.to_lowercase().as_str(), "mastodon")
    }

    #[tracing::instrument(skip(ctx))]
    async fn handle(
        &self,
        ctx: &ActionCtx,
        info: &NodeInfo,
        url: &str,
    ) -> Result<HandleResult, ActivityPubError> {
        let url = Url::parse(url).map_err(ActivityPubError::InvalidPostUrl)?;

        let toot_id = url
            .path_segments()
            .and_then(Iterator::last)
            .unwrap_or_default();

        let toot_info = TootInfo::from_id(&url, toot_id).await?;

        debug!(?toot_info, "Got toot info");

        let toot_url = &toot_info.url;
        if toot_url.host_str() != url.host_str() {
            return Ok(HandleResult::Delegated(super::Delegation {
                url: toot_url.to_string(),
            }));
        }

        let mut urls = toot_info
            .media_urls()
            .into_iter()
            .map(ExtractedUrlInfo::from)
            .collect::<Vec<ExtractedUrlInfo>>();

        urls.push(Twitter.screenshot_tweet_url_info(ctx, &url));

        Ok(HandleResult::Handled(urls))
    }
}

#[derive(derive_more::Debug, Deserialize)]
struct TootInfo {
    #[debug("{:?}", url.as_str())]
    url: Url,
    media_attachments: Vec<MediaAttachment>,
}
impl TootInfo {
    #[tracing::instrument(skip(url))]
    async fn from_id(url: &Url, id: &str) -> Result<Self, ActivityPubError> {
        let api_url = {
            let mut url = url.clone();

            url.set_path(&format!("/api/v1/statuses/{}", id));
            url.query_pairs_mut().clear();

            url
        };
        trace!(?api_url, ?id, "Getting toot info");

        Client::base()?
            .get(api_url.as_str())
            .send()
            .await
            .map_err(ActivityPubError::PostRequest)?
            .json()
            .await
            .map_err(ActivityPubError::PostParse)
    }

    fn media_urls(&self) -> Vec<Url> {
        self.media_attachments
            .iter()
            .map(|x| x.url.clone())
            .collect()
    }
}

#[derive(derive_more::Debug, Deserialize)]
struct MediaAttachment {
    #[debug("{:?}", url.as_str())]
    url: Url,
}

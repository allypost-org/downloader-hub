use std::{collections::HashMap, iter::Iterator};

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
pub struct Misskey;

#[async_trait::async_trait]
impl super::APResolver for Misskey {
    fn can_handle(&self, info: &NodeInfo, _url: &str) -> bool {
        matches!(
            info.software.name.to_lowercase().as_str(),
            "misskey" | "sharkey"
        )
    }

    #[tracing::instrument(skip(ctx))]
    async fn handle(
        &self,
        ctx: &ActionCtx,
        info: &NodeInfo,
        url: &str,
    ) -> Result<HandleResult, ActivityPubError> {
        let url = Url::parse(url).map_err(ActivityPubError::InvalidPostUrl)?;

        let post_id = url
            .path_segments()
            .and_then(Iterator::last)
            .unwrap_or_default();

        trace!(?post_id, "Got post ID");

        let post_info = PostInfo::from_id(&url, post_id).await?;

        debug!(?post_info, "Got post info");

        let mut urls = post_info
            .media_urls()
            .into_iter()
            .map(ExtractedUrlInfo::from)
            .collect::<Vec<ExtractedUrlInfo>>();

        urls.push(Twitter.screenshot_tweet_url_info(ctx, &url));

        Ok(HandleResult::Handled(urls))
    }
}

#[derive(Debug, Deserialize)]
struct PostInfo {
    files: Vec<PostFile>,
}
impl PostInfo {
    #[tracing::instrument(skip(url))]
    async fn from_id(url: &Url, id: &str) -> Result<Self, ActivityPubError> {
        let api_url = {
            let mut url = url.clone();

            url.set_path("/api/notes/show");
            url.query_pairs_mut().clear();

            url
        };
        trace!(?api_url, ?id, "Getting post info");

        let body = std::iter::once(("noteId", id)).collect::<HashMap<_, _>>();

        Client::base()?
            .post(api_url)
            .json(&body)
            .send()
            .await
            .map_err(ActivityPubError::PostRequest)?
            .json()
            .await
            .map_err(ActivityPubError::PostParse)
    }

    fn media_urls(&self) -> Vec<Url> {
        self.files.iter().map(|x| x.url.clone()).collect()
    }
}

#[derive(derive_more::Debug, Deserialize)]
struct PostFile {
    #[debug("{:?}", url.as_str())]
    url: Url,
}

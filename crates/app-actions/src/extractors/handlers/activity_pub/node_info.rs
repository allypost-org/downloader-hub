use app_requests::Client;
use http::header;
use serde::Deserialize;
use tracing::{debug, trace};
use url::Url;

use crate::extractors::ActivityPubError;

#[derive(Debug, Deserialize)]
pub struct NodeInfo {
    pub software: NodeInfoSoftware,
}

#[derive(Debug, Deserialize)]
pub struct NodeInfoSoftware {
    pub name: String,
    pub version: String,
}

#[tracing::instrument]
pub async fn fetch_node_info(node_url: &str) -> Result<NodeInfo, ActivityPubError> {
    #[derive(Debug, Deserialize)]
    struct NodeInfoList {
        links: Vec<NodeInfoLink>,
    }

    #[derive(derive_more::Debug, Deserialize)]
    struct NodeInfoLink {
        rel: String,
        #[debug("{:?}", href.as_str())]
        href: Url,
    }

    let url = {
        let mut url = Url::parse(node_url).map_err(ActivityPubError::ParseNodeUrl)?;

        url.set_path("/.well-known/nodeinfo");

        url
    };

    debug!("Getting NodeInfo");

    let client = Client::base()?;
    let info_list_resp = client
        .get(url)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(ActivityPubError::NodeInfoRequest)?
        .text()
        .await
        .map_err(ActivityPubError::NodeInfoRequest)?;

    trace!(len = info_list_resp.len(), "Got info list response");

    let info_list = serde_json::from_str::<NodeInfoList>(&info_list_resp)
        .map_err(ActivityPubError::NodeInfoParse)?;

    trace!(?info_list, "Got info list");

    let info_url = info_list
        .links
        .into_iter()
        .find(|x| {
            x.rel
                .starts_with("http://nodeinfo.diaspora.software/ns/schema/2.")
        })
        .map(|x| x.href)
        .ok_or(ActivityPubError::NoNodeInfoUrl)?;

    trace!(?info_url, "Got info URL");

    let info = client
        .get(info_url.as_str())
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(ActivityPubError::NodeInfoFetch)?
        .json::<NodeInfo>()
        .await
        .map_err(ActivityPubError::NodeInfoFetch)?;
    Ok(info)
}

use app_requests::{
    ClientError,
    reqwest::{self, StatusCode},
};
use thiserror::Error;

// Handler error types live here rather than next to each handler:
// `ExtractorError` names them, and `extractors::handlers` already depends on
// `extractors::common`, so defining them in `handlers` would be a module cycle.
#[derive(Debug, Error)]
pub enum TiktokError {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("Failed to create client: {0:?}")]
    CreateClient(#[source] ClientError),
    #[error("Failed to send request to tiktok: {0:?}")]
    Send(#[source] reqwest::Error),
    #[error("Failed to send fallback request to tiktok: {0:?}")]
    SendFallback(#[source] reqwest::Error),
    #[error("Got non-success status code from TikTok: {0:?}")]
    Status(StatusCode),
    #[error("Failed to get response body: {0:?}")]
    Body(#[source] reqwest::Error),
    #[error("Failed to get post data from response body: {0:?}")]
    ParseTask(#[source] tokio::task::JoinError),
    #[error("Failed to parse response body: {0:?}")]
    ParseHtml(#[source] tl::ParseError),
    #[error("Failed to find element with id __UNIVERSAL_DATA_FOR_REHYDRATION__ in response body")]
    DataElementMissing,
    #[error("Failed to get element with id __UNIVERSAL_DATA_FOR_REHYDRATION__ in response body")]
    DataElementUnavailable,
    #[error(
        "Failed to parse post data from element with id __UNIVERSAL_DATA_FOR_REHYDRATION__: {0:?}"
    )]
    ParsePostData(#[source] serde_json::Error),
    #[error("Failed to get video data from post data")]
    NoVideoData,
    #[error("Invalid tiktok video url: {0:?}")]
    InvalidVideoUrl(String),
    #[error("Failed to get media urls from post data")]
    NoMediaUrls,
    #[error("Failed to extract item id from tiktok url for fallback: {0:?}")]
    NoItemId(String),
}

#[derive(Debug, Error)]
pub enum TwitterError {
    #[error("Couldn't get username from URL match")]
    NoUsername,
    #[error("Couldn't get status id from URL match")]
    NoStatusId,
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("Failed to send request: {0:?}")]
    Send(#[source] reqwest::Error),
    #[error("Failed to parse response: {0:?}")]
    Parse(#[source] reqwest::Error),
    #[error("Failed to get tweet data from response: {0:?}")]
    NoTweetData(String),
}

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

#[derive(Debug, Error)]
pub enum ActivityPubError {
    #[error("URL loop detected ({0}). Aborting.")]
    UrlLoop(String),
    #[error(transparent)]
    NoHandlerForSoftware(NoHandlerForSoftware),
    #[error("No handler found for {0:?}")]
    NoHandler(String),
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("Failed to parse URL: {0:?}")]
    ParseNodeUrl(#[source] url::ParseError),
    #[error("Failed to get NodeInfo: {0:?}")]
    NodeInfoRequest(#[source] reqwest::Error),
    #[error("Failed to parse NodeInfo: {0:?}")]
    NodeInfoParse(#[source] serde_json::Error),
    #[error("No NodeInfo URL found")]
    NoNodeInfoUrl,
    #[error(transparent)]
    NodeInfoFetch(reqwest::Error),
    #[error(transparent)]
    InvalidPostUrl(url::ParseError),
    #[error("Failed to get toot info: {0:?}")]
    PostRequest(#[source] reqwest::Error),
    #[error("Failed to parse toot info: {0:?}")]
    PostParse(#[source] reqwest::Error),
}

#[derive(Debug, Error)]
#[error("No handler found for {url:?} on {software} version {version}")]
pub struct NoHandlerForSoftware {
    pub url: String,
    pub software: String,
    pub version: String,
}

#[derive(Debug, Error)]
pub enum ImgurError {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("Failed to send request to imgur: {0:?}")]
    Send(#[source] reqwest::Error),
    #[error("Failed to get text from imgur response: {0:?}")]
    Body(#[source] reqwest::Error),
    #[error("Failed to parse html from imgur: {0:?}")]
    ParseHtml(#[source] tl::ParseError),
    #[error("Failed to get script data")]
    NoScriptData,
    #[error("Failed to get script data from imgur: {0:?}")]
    ParseTask(#[source] tokio::task::JoinError),
    #[error("Failed to deserialize script data from imgur: {0:?}")]
    Deserialize(#[source] serde_json::Error),
    #[error("{0}")]
    MediaUrl(#[source] url::ParseError),
}

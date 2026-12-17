use app_requests::ClientError;
use thiserror::Error;

use crate::extractors::common::extractor_failure::{
    ActivityPubError, BskyError, ImgurError, InstagramError, ThreadsError, TiktokError,
    TumblrError, TwitterError,
};

#[derive(Debug, Error)]
pub enum ExtractorError {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("Failed to get media download urls for tiktok post: {:?}", .0.to_string())]
    Tiktok(#[from] TiktokError),
    #[error(transparent)]
    Twitter(#[from] TwitterError),
    #[error(transparent)]
    Imgur(#[from] ImgurError),
    #[error(transparent)]
    Tumblr(#[from] TumblrError),
    #[error(transparent)]
    Threads(#[from] ThreadsError),
    #[error(transparent)]
    Instagram(#[from] InstagramError),
    #[error("Failed to get bsky media urls: {0}")]
    Bsky(#[from] BskyError),
    #[error(transparent)]
    ActivityPub(#[from] ActivityPubError),
    #[error("No extractor found")]
    NoExtractor,
}

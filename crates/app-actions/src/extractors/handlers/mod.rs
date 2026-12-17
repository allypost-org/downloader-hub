pub mod activity_pub;
pub mod bsky;
pub mod fallthough;
pub mod imgur;
pub mod instagram;
pub mod music;
pub mod reddit;
pub mod threads;
pub mod tiktok;
pub mod tumblr;
pub mod twitter;
pub mod youtube;

use std::sync::Arc;

use super::ExtractorEntry;

/// Order matters: the first extractor whose `can_handle` matches wins, so
/// `Fallthrough` must stay last.
#[must_use]
pub fn all() -> Vec<ExtractorEntry> {
    vec![
        Arc::new(threads::Threads),
        Arc::new(imgur::Imgur),
        Arc::new(instagram::Instagram),
        Arc::new(reddit::Reddit),
        Arc::new(tiktok::Tiktok),
        Arc::new(youtube::Youtube),
        Arc::new(tumblr::Tumblr),
        Arc::new(twitter::Twitter),
        Arc::new(music::Music),
        Arc::new(bsky::Bsky),
        Arc::new(activity_pub::ActivityPub),
        Arc::new(fallthough::Fallthrough),
    ]
}

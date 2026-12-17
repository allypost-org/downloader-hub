pub mod generic;
pub mod music;
pub mod yt_dlp;

use std::sync::Arc;

use super::DownloaderEntry;

#[must_use]
pub fn all() -> Vec<DownloaderEntry> {
    vec![
        Arc::new(yt_dlp::YtDlp),
        Arc::new(generic::Generic),
        Arc::new(music::Music),
    ]
}

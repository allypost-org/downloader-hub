use std::convert::Infallible;

use crate::{
    ActionCtx,
    downloaders::handlers::music::Music as MusicDownloader,
    extractors::{ExtractInfoRequest, ExtractedInfo, Extractor},
    handler::HandlerMeta,
};

#[derive(Debug, Default, Clone)]
pub struct Music;

impl HandlerMeta for Music {
    const NAME: &'static str = "Music";

    fn description(&self) -> &'static str {
        "Download songs from Spotify, Deezer, Tidal, and various other music providers. Depends on \
         external services so may be randomly unavailable."
    }
}

impl Extractor for Music {
    type Error = Infallible;

    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool {
        MusicDownloader::supports(&request.url)
    }

    async fn extract_info(
        &self,
        _ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, Self::Error> {
        Ok(ExtractedInfo::from_url(request, request.url.clone())
            .with_preferred_downloader(Some(MusicDownloader)))
    }
}

use std::convert::Infallible;

use crate::{
    ActionCtx,
    downloaders::handlers::yt_dlp::YtDlp,
    extractors::{ExtractInfoRequest, ExtractedInfo, Extractor},
    handler::HandlerMeta,
};

#[derive(Debug, Default, Clone)]
pub struct Youtube;

impl HandlerMeta for Youtube {
    const NAME: &'static str = "Youtube";

    fn description(&self) -> &'static str {
        "YouTube extractor. Extracts video information from YouTube via yt-dlp."
    }
}

impl Extractor for Youtube {
    type Error = Infallible;

    async fn can_handle(&self, request: &ExtractInfoRequest) -> bool {
        static YT_DOMAINS: [&str; 4] = ["youtube.com", "youtu.be", ".youtube.com", ".youtu.be"];

        let Some(domain) = request.url.domain() else {
            return false;
        };

        YT_DOMAINS.contains(&domain) || YT_DOMAINS.iter().any(|x| domain.ends_with(x))
    }

    async fn extract_info(
        &self,
        _ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, Self::Error> {
        Ok(ExtractedInfo::from_url(request, request.url.clone())
            .with_preferred_downloader(Some(YtDlp)))
    }
}

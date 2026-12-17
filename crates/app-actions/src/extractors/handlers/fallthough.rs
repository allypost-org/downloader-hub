use std::convert::Infallible;

use crate::{
    ActionCtx,
    extractors::{ExtractInfoRequest, ExtractedInfo, Extractor},
    handler::HandlerMeta,
};

#[derive(Debug, Default, Clone)]
pub struct Fallthrough;

impl HandlerMeta for Fallthrough {
    const NAME: &'static str = "Fallthrough";

    fn description(&self) -> &'static str {
        "Fallthrough extractor. Does nothing, just forwards the URL."
    }
}

impl Extractor for Fallthrough {
    type Error = Infallible;

    async fn can_handle(&self, _request: &ExtractInfoRequest) -> bool {
        true
    }

    async fn extract_info(
        &self,
        _ctx: &ActionCtx,
        request: &ExtractInfoRequest,
    ) -> Result<ExtractedInfo, Self::Error> {
        Ok(ExtractedInfo::from_url(request, request.url.clone()))
    }
}

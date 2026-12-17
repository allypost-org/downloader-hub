use std::{collections::HashSet, fmt::Write};

use app_helpers::fs::file_type::{infer_file_type, mime};
use app_requests::{
    Client, ClientError,
    reqwest::{self, Body, multipart},
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::fs::File;
use tokio_util::codec::{BytesCodec, FramedRead};
use tracing::trace;

use crate::{
    ActionCtx,
    actions::{Action, ActionRequest, ActionResult},
    handler::{HandlerError, HandlerMeta},
};

#[derive(Debug, Default, Clone)]
pub struct OcrImage;

#[derive(Debug, Error)]
pub enum OcrImageError {
    #[error("Failed to create client: {0:?}")]
    CreateClient(#[source] ClientError),
    #[error("OCR API URL not set")]
    ApiUrlNotSet,
    #[error("Failed to list OCR engines: {0:?}")]
    ListEngines(#[source] reqwest::Error),
    #[error("Failed to parse OCR engines: {0:?}")]
    ParseEngines(#[source] reqwest::Error),
    #[error(
        "No OCR engine specified. Please specify one using the engine param (eg. <code>/act {0} \
         engine=ocrs</code>). You can see the available engines using <code>/act {0} \
         list-engines</code>."
    )]
    NoEngine(&'static str),
    #[error("Failed to open file: {0:?}")]
    OpenFile(#[source] std::io::Error),
    #[error("Failed to set MIME type: {0:?}")]
    MimeType(#[source] reqwest::Error),
    #[error("Failed to run OCR: {0:?}")]
    Run(#[source] reqwest::Error),
    #[error("Failed to parse OCR response: {0:?}")]
    ParseResponse(#[source] reqwest::Error),
}

impl HandlerError for OcrImageError {}

#[derive(Debug, Deserialize)]
struct OcrEndpoint {
    available_handlers: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct OcrResponse {
    data: Vec<OcrResponseEntry>,
}

#[derive(Debug, Deserialize)]
struct OcrResponseEntry {
    text: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct OcrImageOptions {
    pub engine: Option<String>,
    #[serde(default)]
    pub list_engines: bool,
}

impl HandlerMeta for OcrImage {
    const NAME: &'static str = "OcrImage";

    fn description(&self) -> &'static str {
        "Run OCR on an image. Depends on external service so may be randomly down."
    }

    async fn can_run(&self, ctx: &ActionCtx) -> bool {
        ctx.endpoint.ocr_api_base_url.is_some()
    }
}

impl Action for OcrImage {
    type Error = OcrImageError;

    async fn can_run_for(&self, req: &ActionRequest) -> bool {
        let file_mime = {
            let file_path = req.file_path.clone();
            tokio::task::spawn_blocking(move || infer_file_type(&file_path)).await
        };

        let file_mime = match file_mime {
            Ok(Ok(x)) => x,
            Ok(Err(_)) | Err(_) => return false,
        };

        matches!(file_mime.type_(), mime::IMAGE)
            && matches!(file_mime.subtype().as_str(), "png" | "jpeg" | "webp")
    }

    async fn run(
        &self,
        ctx: &ActionCtx,
        request: &ActionRequest,
    ) -> Result<ActionResult, OcrImageError> {
        let opts = request.options::<OcrImageOptions>().unwrap_or_default();

        trace!(?opts, "Running OCR action");

        let client = Client::base().map_err(OcrImageError::CreateClient)?;

        if opts.list_engines {
            let url = ctx
                .endpoint
                .ocr_api_url("endpoints")
                .ok_or_else(|| OcrImageError::ApiUrlNotSet)?;

            trace!(url = ?url, "Listing OCR engines");

            let res = client
                .get(url)
                .send()
                .await
                .map_err(OcrImageError::ListEngines)?
                .json::<Vec<OcrEndpoint>>()
                .await
                .map_err(OcrImageError::ParseEngines)?;

            let handlers = res
                .into_iter()
                .flat_map(|x| x.available_handlers)
                .collect::<HashSet<_>>();

            let mut text = "Available OCR engines:\n".to_string();
            for handler in handlers {
                if let Err(e) = writeln!(text, "  - {}", handler) {
                    tracing::error!("Failed to write to text: {e:?}");
                }
            }
            text = text.trim().to_string();

            return Ok(ActionResult::text(request, text));
        }

        let engine = match opts.engine {
            Some(engine) => engine,
            None => {
                return Err(OcrImageError::NoEngine(Self::NAME));
            }
        };

        let url = ctx
            .endpoint
            .ocr_api_url(format!("ocr/{}", engine).as_str())
            .ok_or_else(|| OcrImageError::ApiUrlNotSet)?;

        trace!(url = ?url, "Running OCR");

        let form = {
            let file = {
                let file = File::open(&request.file_path)
                    .await
                    .map_err(OcrImageError::OpenFile)?;

                let stream = FramedRead::new(file, BytesCodec::new());

                let stream = Body::wrap_stream(stream);

                let mut file = multipart::Part::stream(stream).file_name(
                    request
                        .file_path
                        .file_name()
                        .map_or_default(|x| x.to_string_lossy().to_string()),
                );

                let file_mime = {
                    let path = request.file_path.clone();

                    tokio::task::spawn_blocking(move || infer_file_type(&path).ok())
                        .await
                        .ok()
                        .flatten()
                };

                if let Some(mime) = file_mime {
                    file = file
                        .mime_str(mime.as_ref())
                        .map_err(OcrImageError::MimeType)?;
                }

                file
            };

            multipart::Form::new().part("file", file)
        };

        trace!(?form, "Built OCR form");

        let res = client
            .post(url)
            .multipart(form)
            .send()
            .await
            .map_err(OcrImageError::Run)?
            .json::<OcrResponse>()
            .await
            .map_err(OcrImageError::ParseResponse)?;

        let text = res
            .data
            .into_iter()
            .map(|x| x.text)
            .collect::<Vec<_>>()
            .join("\n");

        Ok(ActionResult::text(request, text))
    }
}

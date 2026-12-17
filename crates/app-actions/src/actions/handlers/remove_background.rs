use std::{path::Path, string::ToString, time::Duration};

use app_helpers::{
    fs::{
        file_name::file_name_with_suffix,
        file_type::{infer_file_type, mime},
    },
    futures::tryhard,
};
use app_requests::{
    Client, ClientError,
    reqwest::{self, Body, multipart},
};
use futures::StreamExt;
use http::header;
use thiserror::Error;
use tokio::{fs::File, io::AsyncWriteExt};
use tokio_util::codec::{BytesCodec, FramedRead};
use tracing::{trace, warn};

use crate::{
    ActionCtx,
    actions::{Action, ActionRequest, ActionResult},
    fixers::{FixRequest, Fixer, handlers::crop_image::CropImage},
    handler::{HandlerError, HandlerMeta},
};

#[derive(Debug, Default, Clone)]
pub struct RemoveBackground;

#[derive(Debug, Error)]
pub enum RemoveBackgroundError {
    #[error("Failed to create client: {0:?}")]
    CreateClient(#[source] ClientError),
    #[error("Failed to run remove background task: {0:?}")]
    RunTask(#[source] reqwest::Error),
    #[error("Failed to parse remove background response: {0:?}")]
    ParseTaskResponse(#[source] reqwest::Error),
    #[error("Failed to create output file: {0:?}")]
    CreateOutput(#[source] std::io::Error),
    #[error("Failed to download file: {0:?}")]
    Download(#[source] reqwest::Error),
    #[error("Failed to write to output file: {0:?}")]
    WriteOutput(#[source] std::io::Error),
    #[error("Failed to flush output file: {0:?}")]
    FlushOutput(#[source] std::io::Error),
    #[error("Failed to open file: {0:?}")]
    OpenFile(#[source] std::io::Error),
    #[error("Failed to get file metadata: {0:?}")]
    FileMetadata(#[source] std::io::Error),
    #[error("Failed to set MIME type: {0:?}")]
    MimeType(#[source] reqwest::Error),
    #[error("Failed to run file upload task: {0:?}")]
    Upload(#[source] reqwest::Error),
    #[error("Failed to parse file upload response: {0:?}")]
    ParseUpload(#[source] reqwest::Error),
    #[error("Failed to delete remote file: {0:?}")]
    DeleteUpload(#[source] reqwest::Error),
}

impl HandlerError for RemoveBackgroundError {}

impl HandlerMeta for RemoveBackground {
    const NAME: &'static str = "RemoveBackground";

    fn description(&self) -> &'static str {
        "Remove background from image"
    }
}

impl Action for RemoveBackground {
    type Error = RemoveBackgroundError;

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
    }

    async fn run(
        &self,
        ctx: &ActionCtx,
        request: &ActionRequest,
    ) -> Result<ActionResult, RemoveBackgroundError> {
        trace!("Running remove background action");
        let output_file_path = request
            .output_dir
            .join(file_name_with_suffix(&request.file_path, "fg").with_extension("png"));

        trace!("Output file path: {output_file_path:?}");

        let client = Client::base().map_err(RemoveBackgroundError::CreateClient)?;

        let remote_file_url = TempFileUpload::upload(&client, &request.file_path).await?;

        let bg_removed_url = tryhard::retry_fn(|| {
            let url = remote_file_url.file_url.clone();

            async move {
                trace!("Running remove background task");
                Client::base()
                    .map_err(|e| {
                        trace!("Failed to run remove background task: {e:?}");
                        RemoveBackgroundError::CreateClient(e)
                    })?
                    .post("https://www.birefnet.top/api/generate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .json(&serde_json::json!({
                        "imageUrl": url,
                    }))
                    .send()
                    .await
                    .and_then(app_requests::reqwest::Response::error_for_status)
                    .map_err(|e| {
                        trace!("Failed to run remove background task: {e:?}");
                        RemoveBackgroundError::RunTask(e)
                    })?
                    .json::<serde_json::Value>()
                    .await
                    .map(|x| x.as_str().unwrap_or_default().to_string())
                    .map_err(|e| {
                        trace!("Failed to run remove background task: {e:?}");
                        RemoveBackgroundError::ParseTaskResponse(e)
                    })
            }
        })
        .retries(5)
        .fixed_backoff(Duration::from_secs(1))
        .await;

        if let Err(e) = remote_file_url.delete_uploaded_file().await {
            warn!("Failed to delete uploaded file: {e:?}");
        }

        let bg_removed_url = bg_removed_url?;

        trace!(?bg_removed_url, "Removed background url");

        let mut file = File::create(&output_file_path)
            .await
            .map_err(RemoveBackgroundError::CreateOutput)?;

        trace!("Downloading file");
        let mut res = client
            .get(bg_removed_url)
            .send()
            .await
            .and_then(app_requests::reqwest::Response::error_for_status)
            .map_err(RemoveBackgroundError::Download)?
            .bytes_stream();

        while let Some(Ok(chunk)) = res.next().await {
            file.write_all(chunk.as_ref())
                .await
                .map_err(RemoveBackgroundError::WriteOutput)?;
        }
        trace!("File downloaded");
        file.flush()
            .await
            .map_err(RemoveBackgroundError::FlushOutput)?;
        trace!("File flushed");

        let res = CropImage
            .run(ctx, &FixRequest::new(&output_file_path))
            .await;

        if let Ok(res) = res {
            if let Err(e) = tokio::fs::remove_file(&output_file_path).await {
                warn!(path = ?output_file_path, "Failed to remove file: {e:?}");
            }

            Ok(ActionResult::path(request, res.file_path))
        } else {
            Ok(ActionResult::path(request, output_file_path))
        }
    }
}

#[derive(Debug)]
struct TempFileUpload {
    file_url: String,
    token: Option<String>,
}
impl TempFileUpload {
    const SERVICE_URL: &'static str = "https://0x0.st";

    pub async fn upload(
        client: &app_requests::reqwest::Client,
        file_path: &Path,
    ) -> Result<Self, RemoveBackgroundError> {
        let form = {
            let file = {
                let file = File::open(&file_path)
                    .await
                    .map_err(RemoveBackgroundError::OpenFile)?;

                let metadata = file
                    .metadata()
                    .await
                    .map_err(RemoveBackgroundError::FileMetadata)?;

                let stream = FramedRead::new(file, BytesCodec::new());

                let stream = Body::wrap_stream(stream);

                let mut file = multipart::Part::stream_with_length(stream, metadata.len())
                    .file_name(
                        file_path
                            .file_name()
                            .map_or_default(|x| x.to_string_lossy().to_string()),
                    );

                let file_mime = {
                    let path = file_path.to_path_buf();

                    tokio::task::spawn_blocking(move || infer_file_type(&path).ok())
                        .await
                        .ok()
                        .flatten()
                };

                if let Some(mime) = file_mime {
                    file = file
                        .mime_str(mime.as_ref())
                        .map_err(RemoveBackgroundError::MimeType)?;
                }

                file
            };

            multipart::Form::new()
                .part("file", file)
                .part("expires", multipart::Part::text("1"))
                .part("secret", multipart::Part::text(""))
        };

        trace!(?form, "Built file upload form");

        trace!(url = ?Self::SERVICE_URL, "Uploading file to temp file upload service");
        let remote_upload_resp = client
            .post(Self::SERVICE_URL)
            .multipart(form)
            .send()
            .await
            .and_then(app_requests::reqwest::Response::error_for_status)
            .map_err(RemoveBackgroundError::Upload)?;

        trace!(?remote_upload_resp, "File upload response");

        let remote_upload_token = remote_upload_resp
            .headers()
            .get("x-token")
            .and_then(|x| x.to_str().ok())
            .map(str::trim)
            .map(ToString::to_string);

        trace!(?remote_upload_token, "File upload token");

        let new = remote_upload_resp
            .text()
            .await
            .map(|x| x.trim().to_string())
            .map(|x| {
                let mut x = Self {
                    file_url: x,
                    token: None,
                };

                if let Some(token) = remote_upload_token {
                    x.token = Some(token);
                }

                x
            })
            .map_err(RemoveBackgroundError::ParseUpload)?;

        trace!(?new, "File upload url");

        Ok(new)
    }

    async fn delete_uploaded_file(&self) -> Result<(), RemoveBackgroundError> {
        let token = match self.token.clone() {
            Some(x) => x,
            None => return Ok(()),
        };

        trace!(url = ?self.file_url, ?token, "Deleting remote file");

        let client = Client::base().map_err(RemoveBackgroundError::CreateClient)?;

        let url = self.file_url.clone();

        let res = client
            .post(url)
            .multipart(
                multipart::Form::new()
                    .part("token", multipart::Part::text(token))
                    .part("delete", multipart::Part::text("")),
            )
            .send()
            .await
            .and_then(app_requests::reqwest::Response::error_for_status)
            .map_err(RemoveBackgroundError::DeleteUpload);

        trace!(?res, "Deleted remote file");

        res.map(|_| ())
    }
}

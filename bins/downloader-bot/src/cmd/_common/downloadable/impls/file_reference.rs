use std::{path::PathBuf, str::FromStr, sync::Arc};

use app_peer_comms::message::v1::common::file::FileReference;
use futures::StreamExt;
use tokio::{fs::File, io::AsyncWriteExt};
use tracing::debug;

use super::Downloadable;

#[derive(Debug, thiserror::Error)]
pub enum FileReferenceDownloadError {
    #[error(transparent)]
    Client(app_requests::reqwest::Error),
    #[error(transparent)]
    Method(#[from] http::method::InvalidMethod),
    #[error("Failed to connect to download endpoint")]
    Connect(#[source] app_requests::reqwest::Error),
    #[error("Got error for status while downloading from endpoint")]
    Status(#[source] app_requests::reqwest::Error),
    #[error(transparent)]
    Chunk(app_requests::reqwest::Error),
    #[error("Could not write to file while downloading")]
    Write(#[source] std::io::Error),
    #[error("Failed to download file via iroh ticket")]
    Ticket(#[from] app_peer_comms::TicketDownloadError),
}

impl Downloadable for FileReference {
    type Error = FileReferenceDownloadError;

    fn suggested_name(&self) -> Option<Arc<str>> {
        match self {
            Self::Url(_) => None,
            Self::BlobTicket(ticket) => Some(ticket.file_name.clone()),
        }
    }

    async fn download_into(
        &self,
        peering: &app_peer_comms::PeeringEndpoint,
        mut to: File,
    ) -> Result<Option<PathBuf>, Self::Error> {
        debug!(from = ?self, "Downloading file");
        let res = match self {
            Self::Url(url) => {
                let headers = url
                    .headers
                    .iter()
                    .filter_map(|h| {
                        let k = h.key.parse().ok()?;
                        let v = h.value.parse().ok()?;
                        Some((k, v))
                    })
                    .collect();

                let mut resp = app_requests::Client::builder()
                    .build()
                    .map_err(FileReferenceDownloadError::Client)?
                    .request(url.method.parse()?, url.url.clone())
                    .headers(headers)
                    .send()
                    .await
                    .map_err(FileReferenceDownloadError::Connect)?
                    .error_for_status()
                    .map_err(FileReferenceDownloadError::Status)?
                    .bytes_stream();

                while let Some(chunk) = resp.next().await {
                    let chunk = match chunk {
                        Ok(x) => x,
                        Err(e) => {
                            debug!(?e, "Got error while downloading file");
                            return Err(FileReferenceDownloadError::Chunk(e));
                        }
                    };

                    to.write_all(&chunk)
                        .await
                        .map_err(FileReferenceDownloadError::Write)?;
                }

                Ok(None)
            }

            Self::BlobTicket(ticket) => peering
                .download_ticket_into(ticket.ticket.clone(), &mut to)
                .await
                .map(|_| PathBuf::from_str(ticket.file_name.as_ref()).ok())
                .map_err(FileReferenceDownloadError::Ticket),
        };

        debug!(?res, "Finished downloading file");

        res
    }
}

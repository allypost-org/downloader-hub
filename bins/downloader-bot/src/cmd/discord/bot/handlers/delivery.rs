use std::sync::Arc;

use serenity::all::CreateMessage;
use tracing::{trace, warn};

use crate::cmd::{
    _common::{
        button_action::ButtonAction,
        request_processor::{DownloadedFile, PlatformDelivery, StatusControls, UploadFailure},
    },
    discord::bot::helpers::{file_group::send_attachment_groups, status_message::StatusMessage},
};

impl PlatformDelivery for StatusMessage {
    async fn update_status_message(&mut self, text: &str, controls: StatusControls) {
        let button = match controls {
            StatusControls::None => None,
            StatusControls::Cancel => self
                .job_id()
                .map(|request_id| ButtonAction::Cancel(Arc::clone(request_id))),
        };
        self.update_message_with_button(text, button).await;
    }

    async fn send_supplemental_message(&self, text: &str) {
        self.send_additional_message(text).await;
    }

    async fn delete_status_message(&self) {
        self.delete_message().await;
    }

    fn is_owner_request(&self) -> bool {
        self.bot()
            .owner_id()
            .is_some_and(|owner_id| self.author_id() == owner_id)
    }

    async fn copy_files_to_owner_dir(
        &self,
        files: &[DownloadedFile],
    ) -> Result<(), std::io::Error> {
        copy_files_to_save_dir(files, self.bot().owner_download_dir()).await
    }

    async fn send_batches(&self, files: &[DownloadedFile]) -> Vec<UploadFailure> {
        let max_bytes = self.max_filesize();

        let reference = self.original_message_reference();
        let channel_id = self.channel_id();
        let http = Arc::clone(self.bot().bot());

        send_attachment_groups(
            files
                .iter()
                .map(|file| (&file.file, file.suggested_name.as_ref())),
            max_bytes,
            move |group: Vec<serenity::all::CreateAttachment>| {
                let reference = reference.clone();
                let http = Arc::clone(&http);
                trace!(group_len = group.len(), "Uploading attachment group");
                let mut builder = CreateMessage::new().reference_message(reference);
                for att in group {
                    builder = builder.add_file(att);
                }
                async move {
                    match channel_id.send_message(&http, builder).await {
                        Ok(_) => {
                            trace!("Attachment group sent");
                            Ok(())
                        }
                        Err(e) => {
                            warn!(?e, "Failed to send attachment group");
                            Err(DiscordUploadFailed(Box::new(e)))
                        }
                    }
                }
            },
        )
        .await
        .into_iter()
        .map(|f| UploadFailure {
            path: Some(f.path),
            error: f.error,
        })
        .collect()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("failed to upload to Discord: {0}")]
struct DiscordUploadFailed(#[source] Box<serenity::Error>);

#[tracing::instrument(skip_all)]
async fn copy_files_to_save_dir(
    files: &[DownloadedFile],
    download_dir: Option<std::path::PathBuf>,
) -> Result<(), std::io::Error> {
    let Some(download_dir) = download_dir else {
        return Ok(());
    };

    for DownloadedFile {
        file,
        suggested_name,
    } in files
    {
        let file = file.path();
        let file_name = suggested_name
            .as_ref()
            .and_then(|n| n.file_name())
            .or_else(|| file.file_name())
            .map(std::borrow::ToOwned::to_owned);

        let Some(file_name) = file_name else {
            continue;
        };
        let dest = download_dir.join(file_name);

        trace!(?file, ?dest, "Copying file to download directory");
        tokio::fs::copy(file, &dest).await?;
        trace!(?file, ?dest, "Copied file to download directory");
    }

    Ok(())
}

pub use crate::cmd::_common::request_processor::{supervisor, watch_and_process};

pub async fn start_request_task(
    rpc: Arc<crate::peering::rpc::RpcClient>,
    request_id: Arc<str>,
    status_message: StatusMessage,
    is_recovery: bool,
) {
    supervisor()
        .start(
            request_id.clone(),
            watch_and_process(rpc, request_id, status_message, is_recovery),
        )
        .await;
}

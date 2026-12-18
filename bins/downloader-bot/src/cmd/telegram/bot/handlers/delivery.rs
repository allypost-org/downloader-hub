use std::{path::PathBuf, sync::Arc};

use teloxide::{
    payloads::{SendDocumentSetters, SendMediaGroupSetters},
    prelude::Requester,
    requests::Request,
    types::{InputFile, ReplyParameters},
};
use tracing::{trace, warn};

use crate::cmd::{
    _common::{
        button_action::ButtonAction,
        request_processor::{DownloadedFile, PlatformDelivery, StatusControls, UploadFailure},
    },
    telegram::bot::helpers::{
        file_group::{MediaGroup, MediaGroups, files_to_input_media_groups},
        retried::try_send_to_retrying,
        status_message::StatusMessage,
    },
};

impl PlatformDelivery for StatusMessage {
    async fn update_status_message(&mut self, text: &str, controls: StatusControls) {
        let markup = match controls {
            StatusControls::None => None,
            StatusControls::Cancel => self.job_id().and_then(|request_id| {
                ButtonAction::Cancel(Arc::clone(request_id)).telegram_keyboard()
            }),
        };
        self.update_message_with_markup(text, markup).await;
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
            .is_some_and(|owner_id| self.chat_id().as_user().is_some_and(|x| x == owner_id))
    }

    async fn copy_files_to_owner_dir(
        &self,
        files: &[DownloadedFile],
    ) -> Result<(), std::io::Error> {
        copy_files_to_save_dir(files, self.bot().owner_download_dir()).await
    }

    async fn send_batches(&self, files: &[DownloadedFile]) -> Vec<UploadFailure> {
        let MediaGroups {
            groups: media_groups,
            png_documents,
            failed,
        } = files_to_input_media_groups(
            Arc::clone(&self.bot().dependency_paths),
            files.iter().map(|file| &file.file),
            self.max_filesize(),
        )
        .await;

        let replying_to_id = self.msg_replying_to_id();
        let chat_id = self.chat_id();
        let tg = self.bot_arc();
        let mut failures = failed
            .into_iter()
            .map(|f| UploadFailure {
                path: Some(f.path),
                error: f.error,
            })
            .collect::<Vec<_>>();

        for MediaGroup { media, paths } in media_groups {
            let tg = Arc::clone(&tg);
            let res = try_send_to_retrying(
                chat_id,
                media,
                Box::new(move |chat_id, media| {
                    let tg = Arc::clone(&tg);
                    async move {
                        tg.send_media_group(chat_id, media)
                            .reply_parameters(
                                ReplyParameters::new(replying_to_id).allow_sending_without_reply(),
                            )
                            .send()
                            .await
                    }
                }),
            )
            .await;

            match res {
                Ok(_) => trace!("Media group sent"),
                Err(e) => {
                    warn!(?e, "Failed to send media group");
                    let error = e.to_string();
                    failures.extend(paths.into_iter().map(|path| UploadFailure {
                        path: Some(path),
                        error: error.clone(),
                    }));
                }
            }
        }

        let send_as_media_keyboard = ButtonAction::SendAsMedia.telegram_keyboard();
        for path in png_documents {
            let tg = Arc::clone(&tg);
            let res = try_send_to_retrying(
                chat_id,
                (path.clone(), send_as_media_keyboard.clone()),
                Box::new(move |chat_id, (path, keyboard)| {
                    let tg = Arc::clone(&tg);
                    async move {
                        let request = tg
                            .send_document(chat_id, InputFile::file(path))
                            .reply_parameters(
                                ReplyParameters::new(replying_to_id).allow_sending_without_reply(),
                            );
                        match keyboard {
                            Some(keyboard) => request.reply_markup(keyboard).send().await,
                            None => request.send().await,
                        }
                    }
                }),
            )
            .await;

            if let Err(e) = res {
                warn!(?e, ?path, "Failed to send PNG document");
                failures.push(UploadFailure {
                    path: Some(path),
                    error: e.to_string(),
                });
            }
        }

        failures
    }
}

#[tracing::instrument(skip_all)]
async fn copy_files_to_save_dir(
    files: &[DownloadedFile],
    download_dir: Option<PathBuf>,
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

use std::sync::Arc;

use app_helpers::fs::temp_dir::TempDir;
use teloxide::{
    payloads::{AnswerCallbackQuerySetters, EditMessageReplyMarkupSetters, SendPhotoSetters},
    prelude::*,
    types::{CallbackQuery, FileId as TelegramFileId, InputFile, ReplyParameters},
};
use tracing::{info, warn};

use crate::cmd::{
    _common::button_action::ButtonAction,
    telegram::bot::{
        TelegramBot,
        helpers::{
            file_group::{PhotoIncompatibility, check_photo_compatible},
            file_id::{FileDownloadError, FileId},
            retried::try_send_to_retrying,
        },
    },
};

#[derive(Debug, thiserror::Error)]
enum SendAsMediaError {
    #[error("failed to create a temporary directory: {0}")]
    TempDir(#[source] std::io::Error),
    #[error("failed to download the file from Telegram: {0}")]
    Download(#[source] FileDownloadError),
    #[error("{0}")]
    Incompatible(#[source] PhotoIncompatibility),
    #[error("failed to send the photo: {0}")]
    Send(#[source] teloxide::RequestError),
}

impl SendAsMediaError {
    const fn is_retryable(&self) -> bool {
        !matches!(self, Self::Incompatible(_))
    }
}

pub async fn handle(tg: &Arc<TelegramBot>, q: &CallbackQuery, msg: &Message) -> ResponseResult<()> {
    let answer = |text: &'static str| tg.answer_callback_query(q.id.clone()).text(text);

    let Some(document) = msg.document() else {
        answer("This message has no file").await?;
        return Ok(());
    };
    let file_id = document.file.id.clone();

    answer("Sending as media...").await?;

    // Removed before the slow part so a double press cannot send twice.
    tg.edit_message_reply_markup(msg.chat.id, msg.id).await?;

    let Err(e) = send_as_media(tg, msg, file_id).await else {
        info!("Sent document as media");
        return Ok(());
    };

    warn!(?e, "Failed to send document as media");

    if e.is_retryable()
        && let Some(keyboard) = ButtonAction::SendAsMedia.telegram_keyboard()
    {
        tg.edit_message_reply_markup(msg.chat.id, msg.id)
            .reply_markup(keyboard)
            .await?;
    }

    let text = format!("Couldn't send as media: {e}");
    let reply_to = msg.id;
    let tg = Arc::clone(tg);
    try_send_to_retrying(
        msg.chat.id,
        text,
        Box::new(move |chat_id, text| {
            let tg = Arc::clone(&tg);
            async move {
                tg.send_message(chat_id, text)
                    .reply_parameters(ReplyParameters::new(reply_to).allow_sending_without_reply())
                    .await
            }
        }),
    )
    .await?;

    Ok(())
}

async fn send_as_media(
    tg: &Arc<TelegramBot>,
    msg: &Message,
    file_id: TelegramFileId,
) -> Result<(), SendAsMediaError> {
    let temp_dir = TempDir::in_tmp_with_prefix("downloader-bot_send-as-media-")
        .map_err(SendAsMediaError::TempDir)?;

    let path = FileId::from(file_id)
        .download(tg, temp_dir.path())
        .await
        .map_err(SendAsMediaError::Download)?;

    check_photo_compatible(Arc::clone(&tg.dependency_paths), &path)
        .await
        .map_err(SendAsMediaError::Incompatible)?;

    let reply_to = msg.id;
    let tg = Arc::clone(tg);
    try_send_to_retrying(
        msg.chat.id,
        path,
        Box::new(move |chat_id, path| {
            let tg = Arc::clone(&tg);
            async move {
                tg.send_photo(chat_id, InputFile::file(path))
                    .reply_parameters(ReplyParameters::new(reply_to).allow_sending_without_reply())
                    .await
            }
        }),
    )
    .await
    .map_err(SendAsMediaError::Send)?;

    Ok(())
}

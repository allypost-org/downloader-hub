use std::sync::Arc;

use app_helpers::fs::temp_dir::TempDir;
use teloxide::{
    payloads::{AnswerCallbackQuerySetters, EditMessageReplyMarkupSetters, SendPhotoSetters},
    prelude::*,
    types::{
        CallbackQuery, FileId as TelegramFileId, InlineKeyboardButton, InlineKeyboardMarkup,
        InputFile, MaybeInaccessibleMessage, ReplyParameters,
    },
};
use tracing::{Instrument, info, warn};

use crate::cmd::telegram::bot::{
    TelegramBot,
    helpers::{
        file_group::{PhotoIncompatibility, check_photo_compatible},
        file_id::{FileDownloadError, FileId},
        retried::try_send_to_retrying,
    },
};

// Callback data must fit in 64 bytes, so it only names the action. Everything
// else is read back from the message the button is attached to.
const SEND_AS_MEDIA: &str = "send_as_media";

pub fn send_as_media_keyboard() -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new([[InlineKeyboardButton::callback(
        "Send as media",
        SEND_AS_MEDIA,
    )]])
}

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

#[tracing::instrument(name = "callback", skip_all, fields(from = %q.from.id, data = ?q.data))]
pub async fn handle_callback_query(tg: Arc<TelegramBot>, q: CallbackQuery) -> ResponseResult<()> {
    // Downloading and re-uploading can take a while, and the dispatcher
    // processes a chat's updates sequentially.
    tokio::spawn(
        async move {
            if let Err(e) = process(&tg, &q).await {
                warn!(?e, "Failed to handle callback query");
            }
        }
        .in_current_span(),
    );

    Ok(())
}

async fn process(tg: &Arc<TelegramBot>, q: &CallbackQuery) -> ResponseResult<()> {
    let answer = |text: &'static str| tg.answer_callback_query(q.id.clone()).text(text);

    if q.data.as_deref() != Some(SEND_AS_MEDIA) {
        answer("Unknown action").await?;
        return Ok(());
    }

    let Some(msg) = q
        .message
        .as_ref()
        .and_then(MaybeInaccessibleMessage::regular_message)
    else {
        answer("This message is too old, send the link again")
            .show_alert(true)
            .await?;
        return Ok(());
    };

    // `reply_to_message` is missing if the original request was deleted. In
    // that case anyone in the chat may press the button.
    if let Some(requester) = msg.reply_to_message().and_then(|m| m.from.as_ref())
        && requester.id != q.from.id
    {
        answer("Only the person who sent the request can do this").await?;
        return Ok(());
    }

    let Some(document) = msg.document() else {
        answer("This message has no file").await?;
        return Ok(());
    };
    let file_id = document.file.id.clone();

    answer("Sending as media...").await?;

    // Removed before the slow part so a double press cannot send twice.
    tg.edit_message_reply_markup(msg.chat.id, msg.id).await?;

    match send_as_media(tg, msg, file_id).await {
        Ok(()) => info!("Sent document as media"),
        Err(e) => {
            warn!(?e, "Failed to send document as media");

            if e.is_retryable() {
                tg.edit_message_reply_markup(msg.chat.id, msg.id)
                    .reply_markup(send_as_media_keyboard())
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
                            .reply_parameters(
                                ReplyParameters::new(reply_to).allow_sending_without_reply(),
                            )
                            .await
                    }
                }),
            )
            .await?;
        }
    }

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

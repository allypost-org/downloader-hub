mod cancel;
mod send_as_media;

use std::sync::Arc;

use teloxide::{
    payloads::AnswerCallbackQuerySetters,
    prelude::*,
    types::{
        CallbackQuery, InlineKeyboardButton, InlineKeyboardMarkup, MaybeInaccessibleMessage, User,
    },
};
use tracing::{Instrument, warn};

use crate::{
    cmd::{_common::button_action::ButtonAction, telegram::bot::TelegramBot},
    peering::rpc::RpcClient,
};

const MAX_CALLBACK_DATA_BYTES: usize = 64;

impl ButtonAction {
    /// `None` when the encoded action does not fit in Telegram's callback
    /// data limit.
    pub fn telegram_keyboard(&self) -> Option<InlineKeyboardMarkup> {
        let data = self.encode();
        if data.len() > MAX_CALLBACK_DATA_BYTES {
            warn!(action = ?self, "Callback data too long for Telegram");
            return None;
        }

        Some(InlineKeyboardMarkup::new([[
            InlineKeyboardButton::callback(self.label(), data),
        ]]))
    }
}

#[tracing::instrument(name = "callback", skip_all, fields(from = %q.from.id, data = ?q.data))]
pub async fn handle_callback_query(
    tg: Arc<TelegramBot>,
    rpc: Arc<RpcClient>,
    q: CallbackQuery,
) -> ResponseResult<()> {
    // Actions can take a while (downloads, RPCs), and the dispatcher
    // processes a chat's updates sequentially.
    tokio::spawn(
        async move {
            if let Err(e) = process(&tg, &rpc, &q).await {
                warn!(?e, "Failed to handle callback query");
            }
        }
        .in_current_span(),
    );

    Ok(())
}

async fn process(tg: &Arc<TelegramBot>, rpc: &RpcClient, q: &CallbackQuery) -> ResponseResult<()> {
    let answer = |text: &'static str| tg.answer_callback_query(q.id.clone()).text(text);

    let Some(action) = q.data.as_deref().and_then(|data| data.parse().ok()) else {
        answer("Unknown action").await?;
        return Ok(());
    };

    let Some(msg) = q
        .message
        .as_ref()
        .and_then(MaybeInaccessibleMessage::regular_message)
    else {
        answer("This message is too old to act on")
            .show_alert(true)
            .await?;
        return Ok(());
    };

    if !pressed_by_requester(msg, &q.from) {
        answer("Only the person who sent the request can do this").await?;
        return Ok(());
    }

    match action {
        ButtonAction::SendAsMedia => send_as_media::handle(tg, q, msg).await,
        ButtonAction::Cancel(request_id) => cancel::handle(tg, rpc, q, msg, request_id).await,
    }
}

/// Every message carrying a button replies to the user's original request.
/// If that request was deleted, `reply_to_message` is missing and anyone in
/// the chat may press the button.
fn pressed_by_requester(msg: &Message, presser: &User) -> bool {
    msg.reply_to_message()
        .and_then(|m| m.from.as_ref())
        .is_none_or(|requester| requester.id == presser.id)
}

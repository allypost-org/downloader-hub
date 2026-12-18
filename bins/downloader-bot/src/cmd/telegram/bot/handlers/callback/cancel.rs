use std::sync::Arc;

use app_peer_comms::message::v1::central::results::cancel_result::WorkRequestCancelResult;
use teloxide::{payloads::AnswerCallbackQuerySetters, prelude::*, types::CallbackQuery};
use tracing::{debug, info, warn};

use crate::{cmd::telegram::bot::TelegramBot, peering::rpc::RpcClient};

pub async fn handle(
    tg: &Arc<TelegramBot>,
    rpc: &RpcClient,
    q: &CallbackQuery,
    msg: &Message,
    request_id: Arc<str>,
) -> ResponseResult<()> {
    let result = rpc.work_request_cancel(Arc::clone(&request_id)).await;
    info!(?request_id, ?result, "Requested cancellation");

    let (text, remove_button) = match result {
        Ok(WorkRequestCancelResult::Cancelled) => ("Request cancelled", true),
        Ok(WorkRequestCancelResult::AlreadyFinished) => ("This request already finished", true),
        Ok(WorkRequestCancelResult::NotFound) => ("This request no longer exists", true),
        Ok(WorkRequestCancelResult::Unauthorized) => ("This request can't be cancelled", true),
        Ok(WorkRequestCancelResult::BackendError) => {
            ("Couldn't cancel the request, try again", false)
        }
        Err(e) => {
            warn!(?e, "Cancel RPC failed");
            ("Couldn't cancel the request, try again", false)
        }
    };

    tg.answer_callback_query(q.id.clone()).text(text).await?;

    // The request watcher also drops the button when it sees the request
    // fail, so this mostly covers requests nobody is watching any more.
    if remove_button && let Err(e) = tg.edit_message_reply_markup(msg.chat.id, msg.id).await {
        debug!(?e, "Failed to remove cancel button");
    }

    Ok(())
}

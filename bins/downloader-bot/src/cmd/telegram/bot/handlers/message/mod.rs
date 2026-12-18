use std::sync::Arc;

use app_peer_comms::message::v1::{
    central::results::create_result::{CreateResult, CreateResultBanned},
    common::{
        file::{FileReference, FileUrl},
        request_info::RequestInfo,
    },
};
use teloxide::{
    prelude::*,
    types::{Message as TelegramMessage, MessageEntityKind},
};
use tracing::{info, warn};
use url::Url;

use crate::{
    cmd::{
        _common::button_action::ButtonAction,
        telegram::bot::{
            TelegramBot,
            handlers::delivery::start_request_task,
            helpers,
            helpers::{file_id::FileId, status_message::StatusMessage},
        },
    },
    peering::rpc::RpcClient,
};

#[expect(clippy::too_many_lines)]
pub async fn handle_message(
    tg: &Arc<TelegramBot>,
    rpc: &Arc<RpcClient>,
    msg: &TelegramMessage,
) -> ResponseResult<()> {
    info!("Adding download request to queue");

    let max_filesize = tg.effective_max_filesize();
    let mut status_message = StatusMessage::from_message(msg)
        .with_bot(Arc::clone(tg))
        .with_max_filesize(max_filesize);

    let file_id = FileId::from_message(msg);
    let file_urls = {
        let mut urls = urls_in_message(msg);
        urls.sort();
        urls
    };

    if file_id.is_none() && file_urls.is_empty() {
        status_message
            .update_message("Message doesn't contain any file or URL")
            .await;

        return Ok(());
    }

    status_message.update_message("Processing message...").await;

    let place_snapshot = helpers::account::place_from_chat(&msg.chat);
    let user_snapshot = helpers::account::user_from_message(msg);
    {
        let mut users = Vec::new();
        let places = vec![place_snapshot.place.clone()];
        if let Some(user) = &user_snapshot {
            users.push(user.user.clone());
        }
        if let Err(e) = rpc.accounts_upsert(users, places).await {
            warn!(?e, "failed to upsert account metadata");
        }
    }
    let user_ref = user_snapshot.map(|user| user.reference);

    let mut added_some = false;
    for (i, file_url) in file_urls.into_iter().enumerate() {
        let mut url_status_message = status_message
            .send_sub_message(&format!("Processing URL: {}", file_url))
            .await
            .unwrap_or_else(|| status_message.clone());

        let result = match rpc
            .work_request_create(
                RequestInfo::DownloadAndFix({
                    let file_url = FileUrl::from(file_url);

                    FileReference::url(file_url.with_max_filesize(Some(max_filesize)))
                }),
                url_status_message.to_metadata(),
                Some(format!("tg-{}-{}-{}", msg.chat.id, msg.id, i)),
                user_ref.clone(),
                Some(place_snapshot.reference.clone()),
            )
            .await
        {
            Ok(CreateResult::Ok(result)) => result,
            Ok(CreateResult::Banned(CreateResultBanned { reason })) => {
                url_status_message.delete_message().await;
                status_message
                    .update_message(&format!("You are banned: {reason}"))
                    .await;
                return Ok(());
            }
            Ok(res @ CreateResult::RateLimited(_)) => {
                let msg = res
                    .rate_limit_message()
                    .unwrap_or_else(|| "Rate limit exceeded. Try again later.".to_string());
                url_status_message.delete_message().await;
                status_message.update_message(&msg).await;
                return Ok(());
            }
            Ok(_) => {
                url_status_message
                    .update_message("Failed to add URL to queue: central error")
                    .await;

                continue;
            }
            Err(e) => {
                url_status_message
                    .update_message(&format!("Failed to add URL to queue: {}", e))
                    .await;

                continue;
            }
        };

        let mut url_status_message = url_status_message.with_job_id(result.id.clone());
        url_status_message
            .update_message_with_markup(
                "Request added to queue",
                ButtonAction::Cancel(result.id.clone()).telegram_keyboard(),
            )
            .await;

        // Start a supervised per-request watcher for this freshly created
        // request. Not a recovery task (it was just created).
        start_request_task(
            Arc::clone(rpc),
            result.id.clone(),
            url_status_message,
            false,
        )
        .await;

        added_some = true;
    }

    if !added_some {
        status_message
            .update_message("Failed to add any requests to queue")
            .await;

        return Ok(());
    }

    status_message.delete_message().await;

    Ok(())
}

pub fn urls_in_message(msg: &TelegramMessage) -> Vec<Url> {
    let entities = msg
        .parse_entities()
        .or_else(|| msg.parse_caption_entities())
        .unwrap_or_default();

    entities
        .iter()
        .filter_map(|x| {
            if let MessageEntityKind::TextLink { url } = x.kind() {
                return Some(url.clone());
            }
            if x.kind() == &MessageEntityKind::Url {
                return Url::parse(x.text()).ok();
            }
            None
        })
        .collect()
}

use std::sync::Arc;

use app_peer_comms::message::v1::central::results::cancel_result::WorkRequestCancelResult;
use serenity::{
    all::{
        ComponentInteraction, Context, CreateInteractionResponse, CreateInteractionResponseMessage,
        EditInteractionResponse, EditMessage, Interaction, Message, UserId,
    },
    http::Http,
};
use tracing::{debug, info, warn};

use crate::{cmd::_common::button_action::ButtonAction, peering::rpc::RpcClient};

#[tracing::instrument(name = "interaction", skip_all)]
pub async fn handle_interaction(ctx: &Context, rpc: &RpcClient, interaction: Interaction) {
    let Interaction::Component(component) = interaction else {
        return;
    };

    if let Err(e) = handle_component(&ctx.http, rpc, &component).await {
        warn!(?e, custom_id = ?component.data.custom_id, "Failed to handle button press");
    }
}

#[tracing::instrument(skip_all, fields(user = %component.user.id, custom_id = ?component.data.custom_id))]
async fn handle_component(
    http: &Http,
    rpc: &RpcClient,
    component: &ComponentInteraction,
) -> Result<(), Box<serenity::Error>> {
    let request_id = match component.data.custom_id.parse::<ButtonAction>() {
        Ok(ButtonAction::Cancel(request_id)) => request_id,
        Ok(ButtonAction::SendAsMedia) | Err(_) => {
            return reply_ephemeral(http, component, "Unknown action").await;
        }
    };

    if !pressed_by_requester(&component.message, component.user.id) {
        return reply_ephemeral(
            http,
            component,
            "Only the person who sent the request can do this",
        )
        .await;
    }

    cancel(http, rpc, component, request_id).await
}

async fn cancel(
    http: &Http,
    rpc: &RpcClient,
    component: &ComponentInteraction,
    request_id: Arc<str>,
) -> Result<(), Box<serenity::Error>> {
    // Discord fails the interaction if it is not acknowledged within 3
    // seconds, and the RPC may have to wait for a reconnect.
    component.defer_ephemeral(http).await?;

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

    component
        .edit_response(http, EditInteractionResponse::new().content(text))
        .await?;

    // The request watcher also drops the button when it sees the request
    // fail, so this mostly covers requests nobody is watching any more.
    if remove_button
        && let Err(e) = component
            .channel_id
            .edit_message(
                http,
                component.message.id,
                EditMessage::new().components(Vec::new()),
            )
            .await
    {
        debug!(?e, "Failed to remove cancel button");
    }

    Ok(())
}

async fn reply_ephemeral(
    http: &Http,
    component: &ComponentInteraction,
    text: &str,
) -> Result<(), Box<serenity::Error>> {
    component
        .create_response(
            http,
            CreateInteractionResponse::Message(
                CreateInteractionResponseMessage::new()
                    .content(text)
                    .ephemeral(true),
            ),
        )
        .await
        .map_err(Box::new)
}

/// Every message carrying a button replies to the user's original request.
/// If that request was deleted, `referenced_message` is missing and anyone in
/// the channel may press the button.
fn pressed_by_requester(msg: &Message, presser: UserId) -> bool {
    msg.referenced_message
        .as_ref()
        .is_none_or(|requester_msg| requester_msg.author.id == presser)
}

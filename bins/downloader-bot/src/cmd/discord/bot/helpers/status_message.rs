use std::{collections::HashMap, sync::Arc};

use serde::{Deserialize, Serialize};
use serenity::{
    all::{
        ButtonStyle, ChannelId, CreateActionRow, CreateButton, CreateMessage, EditMessage, Message,
        MessageId, MessageReference, MessageReferenceKind, UserId,
    },
    http::{Http, HttpError},
};
use size::Size;
use tracing::{debug, trace, warn};

use super::super::discord_bot::DiscordBot;
use crate::cmd::_common::button_action::ButtonAction;

const MAX_CUSTOM_ID_CHARS: usize = 100;

impl ButtonAction {
    /// Empty when the encoded action does not fit in Discord's custom id
    /// limit.
    pub fn discord_components(&self) -> Vec<CreateActionRow> {
        let custom_id = self.encode();
        if custom_id.chars().count() > MAX_CUSTOM_ID_CHARS {
            warn!(action = ?self, "Custom id too long for Discord");
            return Vec::new();
        }

        vec![CreateActionRow::Buttons(vec![
            CreateButton::new(custom_id)
                .label(self.label())
                .style(ButtonStyle::Secondary),
        ])]
    }
}

fn components_for(button: Option<&ButtonAction>) -> Vec<CreateActionRow> {
    button.map_or_default(ButtonAction::discord_components)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StatusMessage {
    channel_id: ChannelId,
    msg_id: MessageId,
    author_id: UserId,
    #[serde(default)]
    status_msg_id: Option<MessageId>,
    #[serde(default)]
    last_content: Option<String>,
    #[serde(default)]
    max_filesize: Option<Size>,
    #[serde(skip)]
    last_button: Option<ButtonAction>,
    #[serde(skip)]
    job_id: Option<Arc<str>>,
    #[serde(skip)]
    bot: Option<Arc<DiscordBot>>,
}

impl StatusMessage {
    pub const fn new(
        channel_id: ChannelId,
        msg_id: MessageId,
        author_id: UserId,
        status_msg_id: Option<MessageId>,
    ) -> Self {
        Self {
            channel_id,
            msg_id,
            author_id,
            status_msg_id,
            last_content: None,
            max_filesize: None,
            last_button: None,
            job_id: None,
            bot: None,
        }
    }

    pub fn bot(&self) -> &DiscordBot {
        self.bot
            .as_ref()
            .expect("discord bot attached to status message")
    }

    pub fn with_bot(mut self, bot: Arc<DiscordBot>) -> Self {
        self.bot = Some(bot);
        self
    }

    pub fn with_job_id(mut self, job_id: Arc<str>) -> Self {
        self.job_id = Some(job_id);
        self
    }

    fn render(&self, body: &str) -> String {
        let Some(job_id) = &self.job_id else {
            return body.to_string();
        };
        format!("{body}\n---\nJob ID: `{job_id}`")
    }

    pub const fn job_id(&self) -> Option<&Arc<str>> {
        self.job_id.as_ref()
    }

    pub const fn channel_id(&self) -> ChannelId {
        self.channel_id
    }

    pub fn original_message_reference(&self) -> MessageReference {
        MessageReference::new(MessageReferenceKind::default(), self.channel_id)
            .message_id(self.msg_id)
            .fail_if_not_exists(false)
    }

    pub const fn author_id(&self) -> UserId {
        self.author_id
    }

    pub const fn status_msg_id(&self) -> Option<MessageId> {
        self.status_msg_id
    }

    pub fn max_filesize(&self) -> Size {
        self.max_filesize
            .unwrap_or_else(|| self.bot().safe_max_filesize())
    }

    pub const fn with_max_filesize(mut self, max_filesize: Size) -> Self {
        self.max_filesize = Some(max_filesize);
        self
    }

    pub const fn from_message(msg: &Message) -> Self {
        Self::new(msg.channel_id, msg.id, msg.author.id, None)
    }

    fn http(&self) -> &Http {
        self.bot().bot()
    }

    pub async fn send_sub_message(&self, text: &str) -> Option<Self> {
        self.try_send_sub_message(text).await.ok()
    }

    async fn try_send_sub_message(&self, text: &str) -> Result<Self, Box<serenity::Error>> {
        let text = self.render(text);
        let new_msg = self.send_rendered_message(&text, None).await?;

        Ok(Self {
            channel_id: new_msg.channel_id,
            msg_id: self.msg_id,
            author_id: self.author_id,
            status_msg_id: Some(new_msg.id),
            last_content: Some(text),
            max_filesize: self.max_filesize,
            last_button: None,
            job_id: self.job_id.clone(),
            bot: self.bot.clone(),
        })
    }

    pub async fn send_additional_message(&self, text: &str) -> Option<Message> {
        self.try_send_additional_message(text).await.ok()
    }

    async fn try_send_additional_message(
        &self,
        text: &str,
    ) -> Result<Message, Box<serenity::Error>> {
        self.send_rendered_message(&self.render(text), None).await
    }

    async fn send_rendered_message(
        &self,
        text: &str,
        button: Option<&ButtonAction>,
    ) -> Result<Message, Box<serenity::Error>> {
        trace!(channel_id = ?self.channel_id, "Sending additional message");
        let builder = CreateMessage::new()
            .content(text)
            .components(components_for(button))
            .reference_message(self.original_message_reference());
        self.channel_id
            .send_message(self.http(), builder)
            .await
            .map_err(|e| {
                warn!(channel_id = ?self.channel_id, ?e, "Failed to send additional message");
                Box::new(e)
            })
    }

    pub async fn update_message(&mut self, text: &str) {
        self.update_message_with_button(text, None).await;
    }

    pub async fn update_message_with_button(&mut self, text: &str, button: Option<ButtonAction>) {
        if let Err(e) = self.try_update_message(text, button).await {
            warn!(
                channel_id = ?self.channel_id,
                msg_id = ?self.status_msg_id(),
                ?e,
                "Failed to update message"
            );
        }
    }

    async fn try_update_message(
        &mut self,
        text: &str,
        button: Option<ButtonAction>,
    ) -> Result<(), Box<serenity::Error>> {
        let text = self.render(text);
        if self.status_msg_id.is_some()
            && self.last_content.as_deref() == Some(text.as_str())
            && self.last_button == button
        {
            trace!(channel_id = ?self.channel_id, "Status message unchanged, skipping edit");
            return Ok(());
        }

        let Some(msg_id) = self.status_msg_id else {
            let status_msg = self.send_rendered_message(&text, button.as_ref()).await?;
            self.status_msg_id = Some(status_msg.id);
            self.last_content = Some(text);
            self.last_button = button;

            trace!(
                channel_id = ?self.channel_id,
                msg_id = ?self.status_msg_id(),
                "Sent additional message"
            );
            return Ok(());
        };

        // Discord keeps a message's components on edits that leave them out,
        // so they are always set, even to empty, to drop stale buttons.
        let builder = EditMessage::new()
            .content(&text)
            .components(components_for(button.as_ref()));
        let res = self
            .channel_id
            .edit_message(self.http(), msg_id, builder)
            .await;

        if Self::is_unknown_message_err(&res) {
            debug!(
                channel_id = ?self.channel_id,
                msg_id = ?msg_id,
                "Status message disappeared, giving up"
            );
            self.status_msg_id = None;
            self.last_content = None;
            return Err(Box::new(Self::unknown_message_err()));
        }

        if let Err(e) = res {
            warn!(
                channel_id = ?self.channel_id,
                msg_id = ?msg_id,
                ?e,
                "Failed to update message"
            );
            return Err(Box::new(e));
        }

        self.last_content = Some(text);
        self.last_button = button;
        trace!(
            channel_id = ?self.channel_id,
            msg_id = ?msg_id,
            "Updated message"
        );
        Ok(())
    }

    pub async fn delete_message(&self) {
        if let Err(e) = self.try_delete_message().await {
            debug!(
                channel_id = ?self.channel_id,
                msg_id = ?self.status_msg_id(),
                ?e,
                "Failed to delete message"
            );
        }
    }

    async fn try_delete_message(&self) -> Result<(), Box<serenity::Error>> {
        if let Some(id) = self.status_msg_id {
            self.channel_id.delete_message(self.http(), id).await?;
        }
        Ok(())
    }

    const fn is_unknown_message_err(res: &Result<Message, serenity::Error>) -> bool {
        let Err(serenity::Error::Http(HttpError::UnsuccessfulRequest(err))) = res else {
            return false;
        };
        err.status_code.as_u16() == 404 || err.error.code == 10008
    }

    const fn unknown_message_err() -> serenity::Error {
        serenity::Error::Other("Status message not found")
    }
}

impl StatusMessage {
    pub fn to_metadata(&self) -> HashMap<String, String> {
        let s = serde_json::to_string(self).expect("Failed to serialize status message");
        HashMap::from_iter([("status_message".to_string(), s)])
    }

    pub fn from_metadata(metadata: &HashMap<String, String>) -> Result<Self, serde_json::Error> {
        let s = metadata.get("status_message").ok_or_else(|| {
            <serde_json::Error as serde::de::Error>::custom("Missing status message")
        })?;

        serde_json::from_str(s)
    }
}

impl From<Message> for StatusMessage {
    fn from(msg: Message) -> Self {
        Self::from_message(&msg)
    }
}

impl From<&Message> for StatusMessage {
    fn from(msg: &Message) -> Self {
        Self::from_message(msg)
    }
}

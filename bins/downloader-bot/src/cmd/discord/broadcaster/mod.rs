use std::sync::Arc;

use serenity::all::{ChannelId, CreateMessage, EditMessage, Message, ReactionType};
use tokio::sync::broadcast;
use tracing::trace;

#[derive(Debug, Clone)]
pub struct Broadcast {
    pub data: Arc<BroadcastData>,
}

impl Broadcast {
    pub fn from_data<T>(data: T) -> Self
    where
        T: Into<BroadcastData>,
    {
        Self {
            data: Arc::new(data.into()),
        }
    }
}

#[derive(Debug, Clone)]
pub enum BroadcastData {
    Global(CreateMessage),
    ToChannel(ChannelBroadcast),
    Reply(ReplyBroadcast),
    Edit(EditBroadcast),
    Reaction(ReactionBroadcast),
}

#[derive(Debug, Clone)]
pub struct ChannelBroadcast {
    pub channel_id: ChannelId,
    pub message: CreateMessage,
}

#[derive(Debug, Clone)]
pub struct ReplyBroadcast {
    pub message: Message,
    pub reply: CreateMessage,
}

#[derive(Debug, Clone)]
pub struct EditBroadcast {
    pub message: Message,
    pub edit: EditMessage,
}

#[derive(Debug, Clone)]
pub struct ReactionBroadcast {
    pub message: Message,
    pub reaction: ReactionType,
}

impl From<CreateMessage> for BroadcastData {
    fn from(value: CreateMessage) -> Self {
        Self::Global(value)
    }
}

impl From<(ChannelId, CreateMessage)> for BroadcastData {
    fn from(value: (ChannelId, CreateMessage)) -> Self {
        Self::ToChannel(ChannelBroadcast {
            channel_id: value.0,
            message: value.1,
        })
    }
}

impl From<(Message, CreateMessage)> for BroadcastData {
    fn from(value: (Message, CreateMessage)) -> Self {
        Self::Reply(ReplyBroadcast {
            message: value.0,
            reply: value.1,
        })
    }
}

impl From<(Message, EditMessage)> for BroadcastData {
    fn from(value: (Message, EditMessage)) -> Self {
        Self::Edit(EditBroadcast {
            message: value.0,
            edit: value.1,
        })
    }
}

impl From<(Message, ReactionType)> for BroadcastData {
    fn from(value: (Message, ReactionType)) -> Self {
        Self::Reaction(ReactionBroadcast {
            message: value.0,
            reaction: value.1,
        })
    }
}

#[derive(Clone)]
pub struct MessageBroadcaster {
    send: broadcast::Sender<Broadcast>,
}

impl MessageBroadcaster {
    pub fn new() -> Self {
        Self {
            send: broadcast::channel::<Broadcast>(60).0,
        }
    }

    pub fn send_message<T>(&self, msg: T)
    where
        T: Into<Broadcast>,
    {
        _ = self.try_send(msg);
    }

    pub fn try_send<T>(&self, msg: T) -> Result<usize, broadcast::error::SendError<Broadcast>>
    where
        T: Into<Broadcast>,
    {
        let msg = msg.into();

        trace!(?msg, "Broadcasting message");

        self.send.send(msg)
    }

    pub fn recv(&self) -> broadcast::Receiver<Broadcast> {
        self.send.subscribe()
    }
}

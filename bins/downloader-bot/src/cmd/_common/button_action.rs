use std::{str::FromStr, sync::Arc};

/// What a message button does. It is encoded into the button's payload
/// (Telegram callback data, Discord custom id), which both platforms cap
/// tightly, so only identifiers go in here; everything else is read back from
/// the message the button is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ButtonAction {
    SendAsMedia,
    Cancel(Arc<str>),
}

#[derive(Debug, thiserror::Error)]
#[error("unknown button action: {0:?}")]
pub struct UnknownButtonAction(String);

impl ButtonAction {
    pub const fn label(&self) -> &'static str {
        match self {
            Self::SendAsMedia => "Send as media",
            Self::Cancel(_) => "Cancel",
        }
    }

    pub fn encode(&self) -> String {
        match self {
            Self::SendAsMedia => "send_as_media".to_owned(),
            Self::Cancel(request_id) => format!("cancel:{request_id}"),
        }
    }
}

impl FromStr for ButtonAction {
    type Err = UnknownButtonAction;

    fn from_str(data: &str) -> Result<Self, Self::Err> {
        match data.split_once(':') {
            None if data == "send_as_media" => Ok(Self::SendAsMedia),
            Some(("cancel", request_id)) if !request_id.is_empty() => {
                Ok(Self::Cancel(Arc::from(request_id)))
            }
            _ => Err(UnknownButtonAction(data.to_owned())),
        }
    }
}

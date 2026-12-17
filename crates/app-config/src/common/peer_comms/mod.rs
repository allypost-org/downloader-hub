pub use admin::{PeerCommsAdminApiConfig, PeerCommsAdminConfig};
pub use bot::{
    PeerCommsBotConfig, PeerCommsBotTicketConfig, PeerCommsBotTicketFromApiConfig,
    PeerCommsBotTicketFromTicket,
};
pub use central::{PeerCommsCentralConfig, WorkerHttpApiConfig};
pub use common::{
    BindConfig, BlobConfig, DEFAULT_TOPIC_ID, DEFAULT_TOPIC_ID_VERSION, PeerCommsCommonConfig,
    RelayOptions,
};
pub use worker::{
    PeerCommsWorkerConfig, PeerCommsWorkerTicketConfig, PeerCommsWorkerTicketFromApiConfig,
    PeerCommsWorkerTicketFromTicket,
};

pub mod admin;
pub mod bot;
pub mod central;
pub mod common;
pub mod worker;

#[derive(Debug, thiserror::Error)]
pub enum TopicIdError {
    #[error(transparent)]
    Hex(#[from] data_encoding::DecodeError),
    #[error("Topic must be 32 bytes long")]
    Length(usize),
}

pub(crate) fn parse_slice_u8_32(s: &str) -> Result<[u8; 32], TopicIdError> {
    let bytes = data_encoding::HEXLOWER.decode(s.as_bytes())?;
    <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| TopicIdError::Length(bytes.len()))
}

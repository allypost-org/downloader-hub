use _config::CmdConfig;
use tracing::error;

pub mod _config;
pub mod central;

pub fn run(cfg: CmdConfig) {
    if let Err(e) = cfg.run() {
        error!(%e, "Failed to run command");
        std::process::exit(1);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CmdError {
    #[error(transparent)]
    Peering(#[from] app_peer_comms::EndpointBuildError),
}

pub type CmdResult = Result<(), CmdError>;

impl CmdConfig {
    fn run(self) -> CmdResult {
        match self {
            Self::Run(cfg) => central::run(*cfg),
        }
    }
}

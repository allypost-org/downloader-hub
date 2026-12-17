use _config::CmdConfig;
use tracing::error;

pub mod _config;
pub mod list;
pub mod work;

pub fn run(cfg: CmdConfig) {
    if let Err(e) = cfg.run() {
        error!(%e, "Failed to run command");
        std::process::exit(1);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CmdError {
    #[error(transparent)]
    Work(#[from] work::WorkError),
}

impl CmdConfig {
    fn run(self) -> Result<(), CmdError> {
        match self {
            Self::List(cfg) => {
                list::run(*cfg);
                Ok(())
            }
            Self::Run(cfg) => Ok(work::run(*cfg)?),
        }
    }
}

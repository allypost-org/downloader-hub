pub mod _config;
pub mod run;

pub use _config::CmdConfig;

#[derive(Debug, thiserror::Error)]
pub enum CmdError {
    #[error(transparent)]
    Database(#[from] app_database::DatabaseError),
}

pub type CmdResult = Result<(), CmdError>;

pub fn run(cfg: CmdConfig) {
    cfg.run_top();
}

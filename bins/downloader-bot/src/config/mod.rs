use std::path::PathBuf;

use app_config::{
    BootConfig, Dumpable, LogFormat,
    common::{PeerCommsBotConfig, ProgramPathConfig},
};
use clap::Parser;
use serde::{Deserialize, Serialize};
use validator::Validate;

use crate::cmd::_config::CmdConfig;

#[derive(Debug, Clone, Serialize, Deserialize, Parser, Validate, Dumpable)]
pub struct Config {
    /// If set, the log will be written to this file as well as stdout
    #[clap(long, env = "DOWNLOADER_HUB_BOT_LOG_FILE")]
    pub log_file: Option<PathBuf>,

    /// Log format for stderr
    #[clap(long, env = "DOWNLOADER_HUB_LOG_FORMAT", default_value = "pretty")]
    pub log_format: LogFormat,

    /// Log format for the log file (when `--log-file` is set)
    #[clap(long, env = "DOWNLOADER_HUB_LOG_FILE_FORMAT", default_value = "plain")]
    pub log_file_format: LogFormat,

    /// Log level for the log file (when `--log-file` is set).
    /// If not set, falls back to `DOWNLOADER_HUB_LOG_FILE_LEVEL` or `DOWNLOADER_HUB_LOG_LEVEL`.
    #[clap(long)]
    pub log_file_level: Option<String>,

    #[clap(subcommand)]
    #[validate(nested)]
    pub cmd: CmdConfig,

    #[clap(flatten)]
    #[validate(nested)]
    pub peer: PeerCommsBotConfig,

    #[clap(flatten)]
    #[validate(nested)]
    pub dependency_paths: ProgramPathConfig,

    #[clap(flatten)]
    #[validate(nested)]
    #[serde(skip)]
    dump: DumpConfig,
}

impl BootConfig for Config {
    fn resolve_paths(mut self) -> Self {
        self.dependency_paths = self.dependency_paths.resolve_paths();
        self
    }
}

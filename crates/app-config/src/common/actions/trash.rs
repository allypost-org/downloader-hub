use clap::Args;
use serde::{Deserialize, Serialize};
use validator::Validate;

#[derive(Debug, Clone, Default, Serialize, Deserialize, Args, Validate)]
#[clap(next_help_heading = Some("Trash options"))]
pub struct TrashConfig {
    /// Delete replaced files outright instead of moving them to the system trash.
    ///
    /// Files that fixers replace (e.g. the original of a re-encoded video) are sent to
    /// the trash by default, falling back to a plain delete when that fails.
    #[arg(long = "no-trash", env = "MEME_DOWNLOADER_TRASH_DISABLED")]
    pub disabled: bool,
}

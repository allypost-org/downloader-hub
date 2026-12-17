use std::process::Stdio;

use tracing::{debug, trace};

#[derive(Debug, thiserror::Error)]
pub enum YtDlpUpdateError {
    #[error("failed to run yt-dlp: {0}")]
    Run(#[from] std::io::Error),
    #[error("yt-dlp update failed: {0}")]
    Status(String),
}

#[tracing::instrument]
pub async fn update_yt_dlp() -> Result<(), YtDlpUpdateError> {
    debug!("Checking for yt-dlp updates");
    let mut cmd = {
        let mut cmd = tokio::process::Command::new("yt-dlp");
        cmd.arg("--ignore-config");
        cmd.arg("--update");
        cmd.stdin(Stdio::null());

        cmd
    };

    trace!(?cmd, "Updating yt-dlp");

    let res = cmd.output().await?;

    trace!(?res, "yt-dlp update result");

    if !res.status.success() {
        return Err(YtDlpUpdateError::Status(
            String::from_utf8_lossy(&res.stderr).into_owned(),
        ));
    }

    Ok(())
}

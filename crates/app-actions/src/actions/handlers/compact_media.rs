use std::process::Stdio;

use app_helpers::fs::{
    file_name::file_name_with_suffix,
    file_type::{infer_file_type, mime},
};
use thiserror::Error;
use tracing::trace;

use crate::{
    ActionCtx,
    actions::{Action, ActionRequest, ActionResult},
    handler::{HandlerError, HandlerMeta},
};

#[derive(Debug, Default, Clone)]
pub struct CompactMedia;

#[derive(Debug, Error)]
pub enum CompactMediaError {
    #[error("Failed to run ffmpeg: {0:?}")]
    RunFfmpeg(#[source] std::io::Error),
    #[error("ffmpeg exited with error code {0:?}")]
    FfmpegFailed(std::process::Output),
}

impl HandlerError for CompactMediaError {}

impl HandlerMeta for CompactMedia {
    const NAME: &'static str = "CompactMedia";

    fn description(&self) -> &'static str {
        "Compact audio/video files by reducing resolution and/or bitrates."
    }
}

impl Action for CompactMedia {
    type Error = CompactMediaError;

    async fn can_run_for(&self, req: &ActionRequest) -> bool {
        let file_mime = {
            let file_path = req.file_path.clone();
            tokio::task::spawn_blocking(move || infer_file_type(&file_path)).await
        };

        let file_mime = match file_mime {
            Ok(Ok(x)) => x,
            Ok(Err(_)) | Err(_) => return false,
        };

        matches!(file_mime.type_(), mime::VIDEO | mime::AUDIO)
    }

    async fn run(
        &self,
        _ctx: &ActionCtx,
        request: &ActionRequest,
    ) -> Result<ActionResult, CompactMediaError> {
        trace!("Running compact video action");
        let output_file_path = request
            .output_dir
            .join(file_name_with_suffix(&request.file_path, "c"));

        trace!("Output file path: {output_file_path:?}");

        let mut cmd = tokio::process::Command::new("ffmpeg");
        cmd.kill_on_drop(true);
        cmd.arg("-i")
            .arg(&request.file_path)
            .args(["-max_muxing_queue_size", "1024"])
            .args(["-c:v", "libx264"])
            .args(["-crf", "29"])
            .args(["-af", "channelmap=0"])
            .args(["-c:a", "aac"])
            .args(["-b:a", "192k"])
            .args(["-vf", "scale=-2:480"])
            .args(["-preset", "slow"])
            .args(["-movflags", "+faststart"])
            .args(["-map_metadata", "-1"])
            .arg(&output_file_path)
            .stdin(Stdio::null());

        trace!("Running command: {cmd:?}");

        let output = cmd.output().await.map_err(CompactMediaError::RunFfmpeg)?;

        trace!("Command output: {output:?}");

        if !output.status.success() {
            return Err(CompactMediaError::FfmpegFailed(output));
        }

        Ok(ActionResult::path(request, output_file_path))
    }
}

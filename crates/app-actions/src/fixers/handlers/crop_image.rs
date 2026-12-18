use std::process::Stdio;

use app_helpers::fs::{file_type, trash::move_to_trash};
use tokio::process::Command;
use tracing::{debug, warn};

use crate::{
    ActionCtx,
    fixers::{
        FixRequest, FixResult, Fixer,
        common::{
            command::CmdError,
            crop_filter::{CropError, CropFilter},
        },
    },
    handler::HandlerMeta,
};

#[derive(Debug, Default, Clone)]
pub struct CropImage;

impl HandlerMeta for CropImage {
    const NAME: &'static str = "CropImage";

    fn description(&self) -> &'static str {
        "Crops dead space around the image. Any solid color surrounding the image will be cropped \
         quite aggressively."
    }

    async fn can_run(&self, ctx: &ActionCtx) -> bool {
        ctx.dependency_paths.imagemagick_path().is_some()
    }
}

impl Fixer for CropImage {
    type Error = CropError;

    async fn can_run_for(&self, _ctx: &ActionCtx, request: &FixRequest) -> bool {
        let path = request.file_path.clone();
        tokio::task::spawn_blocking(move || file_type::infer_file_type(&path).ok())
            .await
            .ok()
            .flatten()
            .is_some_and(|x| x.type_() == file_type::mime::IMAGE)
    }

    async fn run(&self, ctx: &ActionCtx, request: &FixRequest) -> Result<FixResult, Self::Error> {
        debug!(path = ?request.file_path, "Auto cropping image");

        let input_file_path = &request.file_path;
        let output_file_path = {
            let path = request.file_path.clone();
            let mut file_name = path.file_stem().unwrap_or_default().to_os_string();
            file_name.push(".ac");
            let file_extension = path.extension().unwrap_or_default().to_os_string();
            file_name.push(".");
            file_name.push(file_extension);

            path.with_file_name(file_name)
        };

        let crop_filter =
            CropFilter::from_image_files(ctx, std::slice::from_ref(input_file_path)).await?;

        debug!(?crop_filter, "Got crop filter");

        let mut cmd = {
            let mut cmd = Command::new(
                ctx.dependency_paths
                    .imagemagick_path()
                    .expect("Imagemagick not found"),
            );
            cmd.kill_on_drop(true);
            cmd.arg(input_file_path);
            cmd.arg("-crop")
                .arg(crop_filter.to_imagemagick_dimensions());
            cmd.arg("+repage");
            cmd.arg(&output_file_path);
            cmd.stdin(Stdio::null());
            cmd
        };

        debug!(?cmd, "Running command to crop image");

        let output = cmd
            .output()
            .await
            .map_err(|e| CropError::CommandError(CmdError::Run(e)))?;

        if !output.status.success() {
            debug!(status = ?output.status, "Failed to crop image");
            return Err(CropError::CommandError(CmdError::Imagemagick(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            )));
        }

        if !output_file_path.exists() {
            warn!(
                path = ?output_file_path,
                "Imagemagick did not create the output file",
            );
            return Err(CropError::CommandError(CmdError::ImagemagickNoOutput(
                output_file_path,
            )));
        }

        if let Err(e) = move_to_trash(input_file_path, &ctx.trash) {
            warn!(file = ?input_file_path, ?e, "Failed to move file to trash");
        }

        Ok(FixResult::new(request.clone(), output_file_path))
    }
}

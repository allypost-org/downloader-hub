use std::{ffi::OsStr, path::PathBuf};

use thiserror::Error;
use tokio::fs;
use tracing::{debug, trace};

use crate::{
    ActionCtx,
    fixers::{FixRequest, FixResult, Fixer},
    handler::{HandlerError, HandlerMeta},
};

#[derive(Debug, Default, Clone)]
pub struct FileExtension;

#[derive(Debug, Error)]
pub enum FileExtensionError {
    #[error("Unable to get extension of {0:?}")]
    UnableToGetExtension(PathBuf),
    #[error("Unable to rename file: {0:?}")]
    UnableToRenameFile(#[source] std::io::Error),
    #[error("File type detection crashed: {0:?}")]
    DetectTask(#[from] tokio::task::JoinError),
}

impl HandlerError for FileExtensionError {}

impl HandlerMeta for FileExtension {
    const NAME: &'static str = "FileExtension";

    fn description(&self) -> &'static str {
        "Fix file extensions to match the file type."
    }
}

impl Fixer for FileExtension {
    type Error = FileExtensionError;

    async fn run(&self, _ctx: &ActionCtx, request: &FixRequest) -> Result<FixResult, Self::Error> {
        fix_file_extension(request.clone()).await
    }
}

async fn fix_file_extension(request: FixRequest) -> Result<FixResult, FileExtensionError> {
    let file_path = request.file_path.clone();
    debug!("Checking file extension for {file_path:?}...");

    let extension = file_path.extension().and_then(OsStr::to_str);

    let file_ext = {
        let file_path = file_path.clone();

        tokio::task::spawn_blocking(move || infer::get_from_path(file_path)).await?
    };
    let file_ext = match file_ext {
        Ok(Some(ext)) => ext.extension(),
        Ok(None) | Err(_) => {
            return Err(FileExtensionError::UnableToGetExtension(file_path.clone()));
        }
    };
    debug!("Inferred file extension: {:?}", file_ext);

    if let Some(extension) = extension
        && extension == file_ext
    {
        debug!("File extension is correct");
        return Ok(FixResult::new(request, file_path.clone()));
    }

    trace!(
        "File extension is incorrect ({:?} vs ({:?}))",
        extension, file_ext
    );

    let new_file_path = file_path.with_extension(file_ext);

    debug!("Renaming file from {file_path:?} to {new_file_path:?}");
    match fs::rename(file_path, &new_file_path).await {
        Ok(()) => Ok(FixResult::new(request, new_file_path.clone())),
        Err(e) => Err(FileExtensionError::UnableToRenameFile(e)),
    }
}

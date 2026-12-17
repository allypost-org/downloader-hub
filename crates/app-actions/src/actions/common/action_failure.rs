use std::path::PathBuf;

use app_requests::{ClientError, reqwest};
use thiserror::Error;

// Handler error types live here rather than next to each handler:
// `ActionFailure` names them, and `actions::handlers` already depends on
// `actions::common`, so defining them in `handlers` would be a module cycle.
// Their messages are sent to the requesting user.
#[derive(Debug, Error)]
pub enum ActionFailure {
    #[error(transparent)]
    OcrImage(#[from] OcrImageError),
    #[error(transparent)]
    CompactMedia(#[from] CompactMediaError),
    #[error(transparent)]
    RemoveBackground(#[from] RemoveBackgroundError),
    #[error(transparent)]
    SplitScenes(#[from] SplitScenesError),
    #[error(transparent)]
    RenameToId(#[from] RenameToIdError),
}

#[derive(Debug, Error)]
pub enum OcrImageError {
    #[error("Failed to create client: {0:?}")]
    CreateClient(#[source] ClientError),
    #[error("OCR API URL not set")]
    ApiUrlNotSet,
    #[error("Failed to list OCR engines: {0:?}")]
    ListEngines(#[source] reqwest::Error),
    #[error("Failed to parse OCR engines: {0:?}")]
    ParseEngines(#[source] reqwest::Error),
    #[error(
        "No OCR engine specified. Please specify one using the engine param (eg. <code>/act {0} \
         engine=ocrs</code>). You can see the available engines using <code>/act {0} \
         list-engines</code>."
    )]
    NoEngine(&'static str),
    #[error("Failed to open file: {0:?}")]
    OpenFile(#[source] std::io::Error),
    #[error("Failed to set MIME type: {0:?}")]
    MimeType(#[source] reqwest::Error),
    #[error("Failed to run OCR: {0:?}")]
    Run(#[source] reqwest::Error),
    #[error("Failed to parse OCR response: {0:?}")]
    ParseResponse(#[source] reqwest::Error),
}

#[derive(Debug, Error)]
pub enum CompactMediaError {
    #[error("Failed to run ffmpeg: {0:?}")]
    RunFfmpeg(#[source] std::io::Error),
    #[error("ffmpeg exited with error code {0:?}")]
    FfmpegFailed(std::process::Output),
}

#[derive(Debug, Error)]
pub enum RemoveBackgroundError {
    #[error("Failed to create client: {0:?}")]
    CreateClient(#[source] ClientError),
    #[error("Failed to run remove background task: {0:?}")]
    RunTask(#[source] reqwest::Error),
    #[error("Failed to parse remove background response: {0:?}")]
    ParseTaskResponse(#[source] reqwest::Error),
    #[error("Failed to create output file: {0:?}")]
    CreateOutput(#[source] std::io::Error),
    #[error("Failed to download file: {0:?}")]
    Download(#[source] reqwest::Error),
    #[error("Failed to write to output file: {0:?}")]
    WriteOutput(#[source] std::io::Error),
    #[error("Failed to flush output file: {0:?}")]
    FlushOutput(#[source] std::io::Error),
    #[error("Failed to open file: {0:?}")]
    OpenFile(#[source] std::io::Error),
    #[error("Failed to get file metadata: {0:?}")]
    FileMetadata(#[source] std::io::Error),
    #[error("Failed to set MIME type: {0:?}")]
    MimeType(#[source] reqwest::Error),
    #[error("Failed to run file upload task: {0:?}")]
    Upload(#[source] reqwest::Error),
    #[error("Failed to parse file upload response: {0:?}")]
    ParseUpload(#[source] reqwest::Error),
    #[error("Failed to delete remote file: {0:?}")]
    DeleteUpload(#[source] reqwest::Error),
}

#[derive(Debug, Error)]
pub enum SplitScenesError {
    #[error("Error while creating temp dir: {0:?}")]
    TempDirCreate(#[source] std::io::Error),
    #[error("Error while reading temp dir: {0:?}")]
    TempDirRead(#[source] std::io::Error),
    #[error("Scenedetect not found")]
    ScenedetectNotFound,
    #[error("Error while running scenedetect: {0}")]
    ScenedetectRun(#[source] std::io::Error),
    #[error("Scenedetect exited with error code {0:?}")]
    ScenedetectExited(Option<i32>),
}

#[derive(Debug, Error)]
pub enum RenameToIdError {
    #[error("Couldn't get file name for {0:?}")]
    NoFileName(PathBuf),
    #[error("Couldn't get file extension for {0:?}")]
    NoFileExtension(PathBuf),
    #[error("Failed to rename file: {0:?}")]
    Rename(#[source] std::io::Error),
}

use std::path::PathBuf;

use app_helpers::ffprobe;
use thiserror::Error;

use crate::fixers::common::command::CmdError;

// The handlers' own error types live here rather than next to each handler:
// `FixFailure` names them, and `fixers::handlers` already depends on
// `fixers::common`, so defining them in `handlers` would be a module cycle.
#[derive(Debug, Error)]
pub enum FixFailure {
    #[error(transparent)]
    Crop(#[from] CropError),
    #[error(transparent)]
    CropImage(CmdError),
    #[error(transparent)]
    MediaFormats(#[from] MediaFormatsError),
    #[error(transparent)]
    FileName(#[from] FileNameError),
    #[error(transparent)]
    FileExtension(#[from] FileExtensionError),
}

#[derive(Debug, Error)]
pub enum TranscodeError {
    #[error(transparent)]
    Image(#[from] image::ImageError),
    #[error("Failed to create temporary directory: {0:?}")]
    TempDir(#[source] std::io::Error),
    #[error("Failed to get file name of {0:?}")]
    NoFileName(PathBuf),
    #[error("Failed to get file name with suffix extension of {0:?}")]
    NoSuffixFileName(PathBuf),
    #[error(transparent)]
    Copy(CopyFailed),
    #[error(transparent)]
    Transform(TransformFailed),
    #[error("File has an unknown color type ({0:?}), please report this issue to the developers.")]
    UnknownColorType(image::ColorType),
}

#[derive(Debug, Error)]
#[error("Failed to copy {from:?} to {to:?}: {source:?}")]
pub struct CopyFailed {
    pub from: PathBuf,
    pub to: PathBuf,
    #[source]
    pub source: std::io::Error,
}

#[derive(Debug, Error)]
#[error("Failed transforming {from:?} into {to_extension}")]
pub struct TransformFailed {
    pub from: PathBuf,
    pub to_extension: String,
}

#[derive(Debug, Error)]
pub enum MediaFormatsError {
    #[error(transparent)]
    FfProbeError(#[from] ffprobe::FfProbeError),
    #[error("Failed to get media stream of {0:?}")]
    NoMediaStream(PathBuf),
    #[error("Failed to get codec of {0:?}")]
    CodecName(PathBuf),
    #[error(transparent)]
    CodecFix(#[from] TranscodeError),
    #[error("File has an unknown codec ({0:?}), please report this issue to the developers.")]
    UnknownCodec(String),
}

#[derive(Debug, Error)]
pub enum FileNameError {
    #[error("Failed to get name for file {0:?}")]
    NoName(PathBuf),
    #[error("Failed to get extension for file {0:?}")]
    NoExtension(PathBuf),
    #[error("Failed to rename file: {0:?}")]
    Rename(#[source] std::io::Error),
}

#[derive(Debug, Error)]
pub enum FileExtensionError {
    #[error("Unable to get extension of {0:?}")]
    UnableToGetExtension(PathBuf),
    #[error("Unable to rename file: {0:?}")]
    UnableToRenameFile(#[source] std::io::Error),
}

#[derive(Debug, Error)]
pub enum CropError {
    #[error(transparent)]
    FfProbeError(#[from] ffprobe::FfProbeError),
    #[error(transparent)]
    CommandError(#[from] CmdError),
    #[error("Failed to get width and height of media")]
    NoDimensions(PathBuf),
    #[error(
        "Failed to get file {part} from {path:?}",
        part = .0.part,
        path = .0.path
    )]
    NoFilePart(MissingFilePart),
    #[error("No filters found for {0:?}")]
    NoFilters(PathBuf),
    #[error("Failed to create temp dir")]
    TempDirError(#[source] std::io::Error),
}

#[derive(Debug)]
pub struct MissingFilePart {
    pub part: String,
    pub path: PathBuf,
}

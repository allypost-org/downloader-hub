use std::{
    path::{Path, PathBuf},
    str::FromStr,
};

use file_format::FileFormat;
use infer::get_from_path as infer_from_path;
pub use mime;
use mime::Mime;
use tree_magic_mini::from_filepath as magic_infer_from_filepath;

#[derive(Debug, thiserror::Error)]
pub enum InferFileTypeError {
    #[error("getting file info failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not infer file type for file: {0:?}")]
    Unrecognized(PathBuf),
    #[error("failed to parse mime type: {0}")]
    ParseMime(ParseMimeError),
}

#[derive(Debug, thiserror::Error)]
#[error("invalid MIME type {mime_type:?}")]
pub struct ParseMimeError {
    pub mime_type: String,
    #[source]
    pub source: mime::FromStrError,
}

pub fn infer_file_type(file: &Path) -> Result<Mime, InferFileTypeError> {
    let file = file.to_path_buf();
    let mime_type = infer_from_path(&file)?
        .map(|x| x.mime_type().to_string())
        .or_else(|| {
            FileFormat::from_file(&file)
                .map(|x| x.media_type().to_string())
                .ok()
        })
        .or_else(|| magic_infer_from_filepath(&file).map(ToString::to_string))
        .ok_or_else(|| InferFileTypeError::Unrecognized(file.clone()))?;

    Mime::from_str(&mime_type)
        .map_err(|source| InferFileTypeError::ParseMime(ParseMimeError { mime_type, source }))
}

use std::path::{Path, PathBuf};

use validator::ValidationError;

#[derive(Debug, thiserror::Error)]
pub enum InvalidFileError {
    #[error("File does not exist")]
    Missing,
    #[error("Path is not a valid file")]
    NotAFile,
    #[error("Failed to canonicalize path")]
    Canonicalize(#[source] std::io::Error),
}

impl InvalidFileError {
    // `ValidationError` codes must be `&'static str`.
    const fn as_str(&self) -> &'static str {
        match self {
            Self::Missing => "File does not exist",
            Self::NotAFile => "Path is not a valid file",
            Self::Canonicalize(_) => "Failed to canonicalize path",
        }
    }
}

fn is_file(path: &Path) -> Result<(), InvalidFileError> {
    if !path.exists() {
        return Err(InvalidFileError::Missing);
    }

    if !path.is_file() {
        return Err(InvalidFileError::NotAFile);
    }

    Ok(())
}

// The `validator` crate invokes custom functions with a reference to the exact
// field type, so a `Vec<PathBuf>` field must be validated through `&Vec<PathBuf>`.
// semguard: -rust/borrowed-params -- validator custom functions receive the field type (&Vec<PathBuf>)
pub fn validate_is_files(paths: &Vec<PathBuf>) -> Result<(), ValidationError> {
    for path in paths {
        if let Err(e) = is_file(path) {
            return Err(ValidationError::new(e.as_str()));
        }
    }

    Ok(())
}

pub fn validate_is_file(path: &Path) -> Result<(), ValidationError> {
    if let Err(e) = is_file(path) {
        return Err(ValidationError::new(e.as_str()));
    }

    Ok(())
}

#[must_use]
pub fn value_parser_parse_valid_file() -> impl clap::builder::TypedValueParser {
    move |s: &str| {
        let path = Path::new(s);
        is_file(path)?;

        let path = path
            .to_path_buf()
            .canonicalize()
            .map_err(InvalidFileError::Canonicalize)?;

        Ok::<_, InvalidFileError>(path)
    }
}

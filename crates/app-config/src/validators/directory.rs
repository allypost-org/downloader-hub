use std::path::Path;

use validator::ValidationError;

#[derive(Debug, thiserror::Error)]
pub enum InvalidDirectoryError {
    #[error("Directory does not exist")]
    Missing,
    #[error("Path is not a directory")]
    NotADirectory,
    #[error("Failed to canonicalize path")]
    Canonicalize(#[source] std::io::Error),
}

impl InvalidDirectoryError {
    // `ValidationError` codes must be `&'static str`.
    const fn as_str(&self) -> &'static str {
        match self {
            Self::Missing => "Directory does not exist",
            Self::NotADirectory => "Path is not a directory",
            Self::Canonicalize(_) => "Failed to canonicalize path",
        }
    }
}

fn is_directory(path: &Path) -> Result<(), InvalidDirectoryError> {
    if !path.exists() {
        return Err(InvalidDirectoryError::Missing);
    }

    if !path.is_dir() {
        return Err(InvalidDirectoryError::NotADirectory);
    }

    Ok(())
}

pub fn validate_is_directory(path: &Path) -> Result<(), ValidationError> {
    if let Err(e) = is_directory(path) {
        return Err(ValidationError::new(e.as_str()));
    }

    Ok(())
}

pub fn validate_is_writable_directory(path: &Path) -> Result<(), ValidationError> {
    validate_is_directory(path)?;

    let Ok(metadata) = path.metadata() else {
        return Err(ValidationError::new("Failed to get metadata"));
    };

    if metadata.permissions().readonly() {
        return Err(ValidationError::new("Directory is read-only"));
    }

    Ok(())
}

#[must_use]
pub fn value_parser_parse_valid_directory() -> impl clap::builder::TypedValueParser {
    move |s: &str| {
        let path = Path::new(s);

        is_directory(path)?;

        let path = path
            .to_path_buf()
            .canonicalize()
            .map_err(InvalidDirectoryError::Canonicalize)?;

        Ok::<_, InvalidDirectoryError>(path)
    }
}

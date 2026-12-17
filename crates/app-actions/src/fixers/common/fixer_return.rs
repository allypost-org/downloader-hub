use crate::fixers::common::{
    fix_failure::{CropError, FileExtensionError, FileNameError, MediaFormatsError},
    fix_result::FixResult,
    fixer_error::FixerError,
};

pub type FixerReturn = Result<FixResult, FixerError>;

pub trait IntoFixerReturn {
    fn into_fixer_return(self) -> FixerReturn;
}
impl<T, E> IntoFixerReturn for Result<T, E>
where
    T: Into<FixResult>,
    E: Into<FixerError>,
{
    fn into_fixer_return(self) -> FixerReturn {
        self.map(Into::into).map_err(Into::into)
    }
}

impl IntoFixerReturn for CropError {
    fn into_fixer_return(self) -> FixerReturn {
        Err(FixerError::failed_fix(self))
    }
}

impl IntoFixerReturn for MediaFormatsError {
    fn into_fixer_return(self) -> FixerReturn {
        Err(FixerError::failed_fix(self))
    }
}

impl IntoFixerReturn for FileNameError {
    fn into_fixer_return(self) -> FixerReturn {
        Err(FixerError::failed_fix(self))
    }
}

impl IntoFixerReturn for FileExtensionError {
    fn into_fixer_return(self) -> FixerReturn {
        Err(FixerError::failed_fix(self))
    }
}

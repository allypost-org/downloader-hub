use std::{env, path::PathBuf};

use directories_next::ProjectDirs;

pub static APPLICATION_NAME: &str = match option_env!("APPLICATION_NAME") {
    Some(name) => name,
    None => "downloader-hub",
};
pub static ORGANIZATION_NAME: &str = "allypost";
pub static ORGANIZATION_QUALIFIER: &str = "net";

#[derive(Debug)]
pub struct ProjectConfig;
impl ProjectConfig {
    #[must_use]
    #[inline]
    pub fn config_dir() -> Option<PathBuf> {
        Self::project_dir().map(|x| x.config_dir().into())
    }

    #[must_use]
    #[inline]
    pub fn cache_dir() -> PathBuf {
        Self::project_dir().map_or_else(
            || env::temp_dir().join(APPLICATION_NAME),
            |x| x.cache_dir().into(),
        )
    }

    #[must_use]
    #[inline]
    pub fn project_dir() -> Option<ProjectDirs> {
        ProjectDirs::from(ORGANIZATION_QUALIFIER, ORGANIZATION_NAME, APPLICATION_NAME)
    }
}

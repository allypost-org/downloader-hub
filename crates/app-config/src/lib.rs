pub use app_macros::Dumpable;
pub use common::{AsEntryId, EntryCategory, EntryId, LogFormat};
pub use traits::{BootConfig, DumpConfigType, Dumpable, InitConfigError, Shell};

pub mod common;
pub mod conditional;
pub mod traits;
pub mod validators;

pub const BUILD_DATE: &str = compile_time::datetime_str!();
pub const BUILD_RUSTC_VERSION: &str = compile_time::rustc_version_str!();

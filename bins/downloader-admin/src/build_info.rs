use app_config::common::APPLICATION_NAME;
use const_format::concatcp;

pub static VERSION: &str = env!("CARGO_PKG_VERSION");
pub static NAME_WITH_VERSION: &str = concatcp!(APPLICATION_NAME, " v", VERSION);

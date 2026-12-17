use std::{fs, io, path::Path};

use app_config::common::TrashConfig;
use tracing::debug;

pub fn move_to_trash(f: &Path, config: &TrashConfig) -> Result<(), io::Error> {
    if config.disabled {
        debug!("Deleting file {f:?}");
        return fs::remove_file(f);
    }

    debug!("Sending {f:?} into trash");

    trash::delete(f)
        .or_else(|e| {
            debug!("Failed to put {f:?} into trash: {e:?}");
            debug!("Deleting old file {f:?}");
            fs::remove_file(f)
        })
        .map_err(|e| {
            debug!("Failed to delete old file {f:?}: {e:?}");
            e
        })
}

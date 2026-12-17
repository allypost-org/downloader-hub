use futures::StreamExt;
use tracing::{debug, warn};

use crate::cmd::central::components::state::SharedCentralState;

pub async fn run(state: SharedCentralState) -> crate::cmd::central::components::ComponentResult {
    let mgr = state
        .restrictions
        .load_full()
        .expect("restrictions not initialized");
    let mut stream = state.db().restrictions_watch_all().await?;

    debug!("Restrictions watcher started");

    while let Some(emission) = stream.next().await {
        match emission {
            Ok(rows) => mgr.update(&rows),
            Err(e) => warn!(?e, "Restrictions watch emission error"),
        }
    }

    warn!("Restrictions watch stream ended");
    Ok(())
}

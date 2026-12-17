use std::{future::Future, sync::mpsc, time::Duration};

use tracing::{error, warn};

const FORCE_EXIT_SECS: u64 = 8;

pub fn run_future<F>(fut: F) -> Option<F::Output>
where
    F: Future,
{
    let token = tokio_util::sync::CancellationToken::new();
    let (shutdown_done_tx, shutdown_done_rx) = mpsc::channel::<()>();
    #[cfg(not(target_os = "windows"))]
    {
        let token = token.clone();
        let mut signals = signal_hook::iterator::Signals::new(signal_hook::consts::TERM_SIGNALS)
            .expect("Failed to create signals");

        std::thread::spawn(move || {
            if let Some(signal) = signals.forever().next() {
                warn!("Received signal {signal}, shutting down");
                token.cancel();
                if shutdown_done_rx
                    .recv_timeout(Duration::from_secs(FORCE_EXIT_SECS))
                    .is_err()
                {
                    error!(
                        "Could not shut down gracefully after {FORCE_EXIT_SECS} seconds, \
                         forcefully shutting down"
                    );
                    std::process::exit(1);
                }
            }
        });
    }

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(x) => x,
        Err(err) => {
            error!(?err, "Failed to create tokio runtime");
            std::process::exit(1);
        }
    };

    let res = token.run_until_cancelled(fut);

    let out = runtime.block_on(res);
    // Dropping the runtime waits on in-flight blocking tasks, so the force-exit
    // deadline must keep covering it.
    drop(runtime);
    let _ = shutdown_done_tx.send(());
    out
}

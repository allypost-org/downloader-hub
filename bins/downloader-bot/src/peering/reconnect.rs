use std::{
    future::Future,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use tokio::sync::watch;
use tracing::warn;

/// Bounded backoff (with jitter applied per attempt) for the reconnect loop.
const RECONNECT_BACKOFF: [Duration; 7] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(30),
];

/// Single-flight reconnect state owned by the RPC client. The first caller to
/// arrive performs the bootstrap + reauth; concurrent callers await the same
/// attempt instead of racing independent reconnects.
#[derive(Default)]
pub struct ReconnectCoordinator {
    /// `Some` while a reconnect is in flight; concurrent callers subscribe to
    /// its durable completion result rather than starting a second bootstrap.
    in_flight: Mutex<Option<Arc<ReconnectAttempt>>>,
}

struct ReconnectAttempt {
    completion: watch::Sender<Option<Result<(), ReconnectError>>>,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ReconnectError {
    #[error("reconnect coordinator closed before completion")]
    Closed,
    #[error("reconnect coordinator completed without a result")]
    NoResult,
    #[error("the task leading the reconnect was cancelled before it finished")]
    Cancelled,
}

// Publishes the leader's outcome and clears `in_flight`. If the leader's future
// is dropped mid-attempt (e.g. a caller's `timeout_at` fires), `Drop` publishes
// `Cancelled` instead, so followers wake up and the next caller starts a fresh
// attempt rather than waiting on one that will never complete.
struct LeaderGuard<'a> {
    in_flight: &'a Mutex<Option<Arc<ReconnectAttempt>>>,
    attempt: Option<Arc<ReconnectAttempt>>,
}

impl LeaderGuard<'_> {
    fn finish(mut self, result: Result<(), ReconnectError>) {
        self.publish(result);
    }

    fn publish(&mut self, result: Result<(), ReconnectError>) {
        let Some(attempt) = self.attempt.take() else {
            return;
        };
        let mut guard = self
            .in_flight
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if guard
            .as_ref()
            .is_some_and(|in_flight| Arc::ptr_eq(in_flight, &attempt))
        {
            attempt.completion.send_replace(Some(result));
            guard.take();
        }
    }
}

impl Drop for LeaderGuard<'_> {
    fn drop(&mut self) {
        self.publish(Err(ReconnectError::Cancelled));
    }
}

impl ReconnectCoordinator {
    /// Single-flight reconnect. One caller runs `try_once`; other request tasks
    /// and the heartbeat await the same attempt. Failed attempts retry with
    /// bounded backoff and jitter until they succeed - without a session a bot
    /// can do nothing, so this does not give up.
    #[expect(clippy::option_if_let_else)]
    pub async fn reconnect<F, Fut, E>(&self, try_once: F) -> Result<(), ReconnectError>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<(), E>>,
        E: std::fmt::Debug,
    {
        let (attempt, mut completion, is_leader) = {
            let mut guard = self
                .in_flight
                .lock()
                .expect("reconnect in_flight lock poisoned");
            let selection = if let Some(attempt) = guard.as_ref() {
                let attempt = Arc::clone(attempt);
                (attempt.clone(), attempt.completion.subscribe(), false)
            } else {
                let (completion_tx, completion) = watch::channel(None);
                let attempt = Arc::new(ReconnectAttempt {
                    completion: completion_tx,
                });
                *guard = Some(attempt.clone());
                (attempt, completion, true)
            };
            drop(guard);
            selection
        };

        if !is_leader {
            if completion.borrow_and_update().is_none() {
                completion
                    .changed()
                    .await
                    .map_err(|_| ReconnectError::Closed)?;
            }
            return completion
                .borrow_and_update()
                .clone()
                .unwrap_or(Err(ReconnectError::NoResult));
        }

        let leader = LeaderGuard {
            in_flight: &self.in_flight,
            attempt: Some(attempt),
        };
        retry_with_backoff(try_once).await;
        leader.finish(Ok(()));

        Ok(())
    }
}

async fn retry_with_backoff<F, Fut, E>(try_once: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), E>>,
    E: std::fmt::Debug,
{
    let mut attempt = 0usize;
    loop {
        match try_once().await {
            Ok(()) => return,
            Err(e) => {
                warn!(?e, attempt, "reconnect attempt failed; backing off");
                let base = RECONNECT_BACKOFF[attempt.min(RECONNECT_BACKOFF.len() - 1)];
                let jitter =
                    rand::random_range(0..u64::try_from(base.as_millis().max(1)).unwrap_or(1));
                tokio::time::sleep(Duration::from_millis(jitter)).await;
                attempt = attempt.saturating_add(1);
            }
        }
    }
}

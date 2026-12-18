use std::{ops::ControlFlow, sync::Arc, time::Duration};

use app_peer_comms::{
    irpc::{self, channel::mpsc::Receiver},
    message::v1::{
        central::{
            results::{
                ack_delivery_result::{ClaimedDelivery, WorkRequestAckResult},
                fail_delivery_result::WorkRequestFailDeliveryResult,
                finish_delivery_result::WorkRequestFinishDeliveryResult,
                release_delivery_result::WorkRequestReleaseDeliveryResult,
            },
            work_request::request::status::WorkRequestStatus,
            work_request_watch_event::WorkRequestWatchEvent,
        },
        common::file::FileReference,
    },
};
use tokio::time::{Instant, timeout_at};
use tracing::{debug, info, warn};

use super::{PlatformDelivery, RpcClient, StatusControls, download_and_deliver};
use crate::peering::rpc::{DeliveryAttemptRef, DeliveryFailureRef};

/// Slightly shorter than the 10-minute delivery lease so the bot can release
/// the matching lease itself before the scheduled cleanup normally fires.
const DELIVERY_OPERATION_TIMEOUT: Duration = Duration::from_secs(9 * 60 + 30);
const DELIVERY_LEASE_TIMEOUT: Duration = Duration::from_mins(10);
const MAX_DELIVERY_ATTEMPTS: usize = 5;
const DELIVERY_FAILURE_REASON: &str = "Delivery failed after 5 attempts.";

/// Bounded backoff with jitter between delivery retries (after a release).
const DELIVERY_RETRY_BACKOFF: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
];

const LEASE_RETRY_DELAYS: &[Duration] = &[
    Duration::from_millis(200),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
];

pub(super) enum ClaimOutcome {
    Finished,
    Unavailable,
    Done,
    Continue,
    Reopen,
    Reconnect,
}

struct Claimed {
    files: Arc<[FileReference]>,
}

struct Delivered;

struct DeliveryLease<'a, Stage> {
    rpc: &'a RpcClient,
    request_id: Arc<str>,
    attempt: Arc<str>,
    lease_started_at: Instant,
    stage: Stage,
}

pub(super) async fn claim_and_deliver<P>(
    rx: &mut Receiver<WorkRequestWatchEvent>,
    request_id: Arc<str>,
    platform: &mut P,
    is_recovery: bool,
    delivery_attempts: &mut usize,
    rpc: &RpcClient,
) -> ClaimOutcome
where
    P: PlatformDelivery,
{
    let ack = match rpc.work_request_ack(request_id.clone()).await {
        Ok(ack) => ack,
        Err(e) => {
            warn!(
                ?e,
                ?request_id,
                "ack delivery transport error; reconnecting"
            );
            return ClaimOutcome::Reconnect;
        }
    };

    match ack {
        WorkRequestAckResult::Claimed(ClaimedDelivery {
            delivery_attempt_id,
            files,
        }) => {
            let lease_started_at = Instant::now();
            let lease = DeliveryLease {
                rpc,
                request_id,
                attempt: delivery_attempt_id,
                lease_started_at,
                stage: Claimed { files },
            };
            match lease.deliver(rx, platform, delivery_attempts).await {
                Ok(delivered) => delivered.complete(platform, delivery_attempts).await,
                Err(outcome) => outcome,
            }
        }
        WorkRequestAckResult::AlreadyDelivering => {
            if is_recovery {
                ClaimOutcome::Continue
            } else {
                // race loser: this task's job is done.
                debug!(?request_id, "ack lost race (already delivering)");
                ClaimOutcome::Done
            }
        }
        WorkRequestAckResult::NotWaitingForRequester => {
            debug!(
                ?request_id,
                "ack not waiting for requester; continuing watch"
            );
            ClaimOutcome::Continue
        }
        WorkRequestAckResult::NotFound => {
            debug!(?request_id, "ack not found; exiting task");
            ClaimOutcome::Unavailable
        }
        WorkRequestAckResult::Unauthorized => {
            warn!(?request_id, "ack unauthorized; exiting task");
            ClaimOutcome::Unavailable
        }
        WorkRequestAckResult::BackendError => {
            warn!(?request_id, "ack backend error; reopening stream");
            ClaimOutcome::Reopen
        }
    }
}

#[derive(Debug)]
enum DeliveryAbort {
    Failed(String),
    Unavailable,
}

/// While a delivery attempt runs, the main watch loop cannot consume stream
/// events. Monitor the stream concurrently so admin cancel / terminal states
/// abort in-flight Telegram sends (and other delivery work) promptly.
async fn watch_for_delivery_abort(rx: &mut Receiver<WorkRequestWatchEvent>) -> DeliveryAbort {
    loop {
        match rx.recv().await {
            Ok(Some(WorkRequestWatchEvent::Request(req))) => match req.status() {
                WorkRequestStatus::Failed(failed) => {
                    return DeliveryAbort::Failed(failed.reason.clone());
                }
                WorkRequestStatus::Done(_) => return DeliveryAbort::Unavailable,
                WorkRequestStatus::Pending
                | WorkRequestStatus::InProgress(_)
                | WorkRequestStatus::Delivering(_) => {}
            },
            Ok(Some(WorkRequestWatchEvent::Unavailable) | None) | Err(_) => {
                return DeliveryAbort::Unavailable;
            }
            Ok(Some(_)) => {}
        }
    }
}

impl<'a> DeliveryLease<'a, Claimed> {
    async fn deliver<P: PlatformDelivery>(
        self,
        rx: &mut Receiver<WorkRequestWatchEvent>,
        platform: &mut P,
        delivery_attempts: &mut usize,
    ) -> Result<DeliveryLease<'a, Delivered>, ClaimOutcome> {
        let operation_deadline = self.lease_started_at + DELIVERY_OPERATION_TIMEOUT;
        let download = timeout_at(
            operation_deadline,
            download_and_deliver(
                self.rpc,
                self.request_id.clone(),
                &self.stage.files,
                platform,
            ),
        );

        let result = tokio::select! {
            biased;
            abort = watch_for_delivery_abort(rx) => {
                self.abort(platform, abort).await;
                return Err(ClaimOutcome::Done);
            }
            result = download => result,
        };

        if result.is_err() {
            warn!(request_id = ?self.request_id, "delivery operation timed out; retrying delivery");
            return Err(self.retry(platform, delivery_attempts).await);
        }

        Ok(DeliveryLease {
            rpc: self.rpc,
            request_id: self.request_id,
            attempt: self.attempt,
            lease_started_at: self.lease_started_at,
            stage: Delivered,
        })
    }

    async fn abort<P: PlatformDelivery>(self, platform: &mut P, abort: DeliveryAbort) {
        info!(
            request_id = ?self.request_id,
            ?abort,
            "delivery aborted while request left waiting state"
        );
        if let Err(e) = self.release().await {
            warn!(?e, "failed to release delivery after abort");
        }
        match abort {
            DeliveryAbort::Failed(reason) => {
                platform
                    .update_status_message(
                        &format!("Request failed: {reason}"),
                        StatusControls::None,
                    )
                    .await;
            }
            DeliveryAbort::Unavailable => platform.delete_status_message().await,
        }
    }
}

impl DeliveryLease<'_, Delivered> {
    async fn complete<P: PlatformDelivery>(
        self,
        platform: &mut P,
        delivery_attempts: &mut usize,
    ) -> ClaimOutcome {
        let request_id = &self.request_id;
        let result = self
            .retry_rpc(
                "finish",
                self.lease_started_at + DELIVERY_OPERATION_TIMEOUT,
                || {
                    self.rpc.work_request_finish_delivery(DeliveryAttemptRef {
                        request_id: request_id.clone(),
                        delivery_attempt_id: self.attempt.clone(),
                    })
                },
                |result| {
                    let outcome = match result {
                        WorkRequestFinishDeliveryResult::Ok => {
                            info!(?request_id, "delivery finished");
                            ClaimOutcome::Finished
                        }
                        WorkRequestFinishDeliveryResult::StaleAttempt
                        | WorkRequestFinishDeliveryResult::NotDelivering => {
                            warn!(
                                ?request_id,
                                "finish: stale/not-delivering; returning to watch"
                            );
                            ClaimOutcome::Reopen
                        }
                        WorkRequestFinishDeliveryResult::NotFound => {
                            debug!(?request_id, "finish: request not found");
                            ClaimOutcome::Unavailable
                        }
                        WorkRequestFinishDeliveryResult::Unauthorized => {
                            warn!(?request_id, "finish: unauthorized");
                            ClaimOutcome::Unavailable
                        }
                        WorkRequestFinishDeliveryResult::BackendError => {
                            return ControlFlow::Continue(());
                        }
                    };
                    ControlFlow::Break(outcome)
                },
            )
            .await;

        match result {
            Ok(outcome) => outcome,
            Err(_) => self.retry(platform, delivery_attempts).await,
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum LeaseRetryError {
    #[error("lease deadline reached")]
    Deadline,
    #[error("reconnect timed out")]
    Reconnect,
    #[error("retries exhausted")]
    Exhausted,
}

impl<Stage: Sync> DeliveryLease<'_, Stage> {
    async fn retry<P: PlatformDelivery>(
        self,
        platform: &mut P,
        delivery_attempts: &mut usize,
    ) -> ClaimOutcome {
        *delivery_attempts = delivery_attempts.saturating_add(1);
        if *delivery_attempts >= MAX_DELIVERY_ATTEMPTS {
            return self.fail(platform).await;
        }
        if let Err(e) = self.release().await {
            warn!(?e, request_id = ?self.request_id, "failed to release delivery attempt");
        }
        delivery_retry_backoff(*delivery_attempts).await;
        ClaimOutcome::Reopen
    }

    async fn fail<P: PlatformDelivery>(&self, platform: &mut P) -> ClaimOutcome {
        let request_id = &self.request_id;
        let result = self
            .retry_rpc(
                "fail",
                self.lease_started_at + DELIVERY_LEASE_TIMEOUT,
                || {
                    self.rpc.work_request_fail_delivery(DeliveryFailureRef {
                        request_id: request_id.clone(),
                        delivery_attempt_id: self.attempt.clone(),
                        reason: Arc::from(DELIVERY_FAILURE_REASON),
                    })
                },
                |result| {
                    let outcome = match result {
                        WorkRequestFailDeliveryResult::Failed => ClaimOutcome::Done,
                        WorkRequestFailDeliveryResult::StaleAttempt
                        | WorkRequestFailDeliveryResult::NotDelivering => ClaimOutcome::Reopen,
                        WorkRequestFailDeliveryResult::NotFound => ClaimOutcome::Unavailable,
                        WorkRequestFailDeliveryResult::Unauthorized => {
                            warn!(?request_id, "fail delivery unauthorized");
                            ClaimOutcome::Unavailable
                        }
                        WorkRequestFailDeliveryResult::BackendError => {
                            return ControlFlow::Continue(());
                        }
                    };
                    ControlFlow::Break(outcome)
                },
            )
            .await
            .unwrap_or(ClaimOutcome::Reopen);

        if matches!(result, ClaimOutcome::Done) {
            info!(?request_id, "delivery failed after exhausting attempts");
            platform
                .update_status_message(DELIVERY_FAILURE_REASON, StatusControls::None)
                .await;
        }
        result
    }

    async fn release(&self) -> Result<(), LeaseRetryError> {
        self.retry_rpc(
            "release",
            self.lease_started_at + DELIVERY_LEASE_TIMEOUT,
            || {
                self.rpc.work_request_release_delivery(DeliveryAttemptRef {
                    request_id: self.request_id.clone(),
                    delivery_attempt_id: self.attempt.clone(),
                })
            },
            |result| match result {
                WorkRequestReleaseDeliveryResult::BackendError => ControlFlow::Continue(()),
                // Cleanup or another attempt may have already cleared this lease.
                WorkRequestReleaseDeliveryResult::Released
                | WorkRequestReleaseDeliveryResult::StaleAttempt
                | WorkRequestReleaseDeliveryResult::NotDelivering
                | WorkRequestReleaseDeliveryResult::NotFound
                | WorkRequestReleaseDeliveryResult::Unauthorized => ControlFlow::Break(()),
            },
        )
        .await
    }

    async fn retry_rpc<Response, Output, Call>(
        &self,
        operation: &'static str,
        deadline: Instant,
        mut call: impl FnMut() -> Call + Send,
        mut classify: impl FnMut(Response) -> ControlFlow<Output> + Send,
    ) -> Result<Output, LeaseRetryError>
    where
        Call: Future<Output = Result<Response, irpc::Error>> + Send,
    {
        let request_id = &self.request_id;
        for (attempt, delay) in LEASE_RETRY_DELAYS.iter().enumerate() {
            match timeout_at(deadline, call()).await {
                Ok(Ok(response)) => match classify(response) {
                    ControlFlow::Break(outcome) => return Ok(outcome),
                    ControlFlow::Continue(()) => {
                        warn!(
                            ?request_id,
                            operation, attempt, "delivery backend error; retrying"
                        );
                    }
                },
                Ok(Err(e)) => {
                    warn!(
                        ?e,
                        ?request_id,
                        operation,
                        attempt,
                        "delivery transport error; reconnecting"
                    );
                    let _ = timeout_at(deadline, self.rpc.reconnect())
                        .await
                        .map_err(|_| LeaseRetryError::Reconnect)?;
                }
                Err(_) => return Err(LeaseRetryError::Deadline),
            }
            timeout_at(deadline, tokio::time::sleep(*delay))
                .await
                .map_err(|_| LeaseRetryError::Deadline)?;
        }
        Err(LeaseRetryError::Exhausted)
    }
}

async fn delivery_retry_backoff(attempt: usize) {
    let base = DELIVERY_RETRY_BACKOFF
        .get(attempt.saturating_sub(1))
        .copied()
        .unwrap_or_else(|| DELIVERY_RETRY_BACKOFF[DELIVERY_RETRY_BACKOFF.len() - 1]);
    let jitter = rand::random_range(0..u64::try_from(base.as_millis()).unwrap_or(1).max(1));
    tokio::time::sleep(Duration::from_millis(jitter)).await;
}

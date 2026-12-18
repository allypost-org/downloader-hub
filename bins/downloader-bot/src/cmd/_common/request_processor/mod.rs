use std::{
    collections::HashMap,
    fmt::Write as _,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};

use app_helpers::fs::temp_file::TempFile;
use app_peer_comms::{
    irpc::{self, channel::mpsc::Receiver},
    message::v1::{
        central::{
            work_request::{
                WorkRequest,
                request::status::{ProgressInfo, WorkRequestStatus},
            },
            work_request_watch_event::WorkRequestWatchEvent,
        },
        common::file::FileReference,
    },
};
use futures::{StreamExt, stream::FuturesUnordered};
use tokio::{
    sync::Mutex,
    task::JoinHandle,
    time::{Instant, timeout_at},
};
use tracing::{debug, info, trace, warn};

use crate::{cmd::_common::downloadable::Downloadable, peering::rpc::RpcClient};

mod delivery;

use self::delivery::{ClaimOutcome, claim_and_deliver};

const DOWNLOAD_CONCURRENCY: usize = 4;

/// Per-file download retries. The worker's blob store can transiently fail
/// exports ("entity not found" resets) shortly after an import; the blob is
/// there and later attempts succeed.
const FILE_DOWNLOAD_BACKOFF: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
];
const STATUS_UPDATE_DEBOUNCE: Duration = Duration::from_millis(250);

/// A file downloaded for delivery plus the name the worker suggested for it.
#[derive(Debug)]
pub struct DownloadedFile {
    pub file: TempFile,
    pub suggested_name: Option<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum DeliveryDownloadError {
    #[error("download concurrency limiter closed: {0}")]
    Semaphore(#[from] tokio::sync::AcquireError),
    #[error("temp file task failed: {0}")]
    TempFileTask(#[from] tokio::task::JoinError),
    #[error("temp file error: {0}")]
    TempFile(#[from] std::io::Error),
    #[error(transparent)]
    Download(#[from] <FileReference as Downloadable>::Error),
}

/// A file that failed to upload, with the platform's error message.
#[derive(Debug)]
pub struct UploadFailure {
    pub path: Option<PathBuf>,
    pub error: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusControls {
    None,
    Cancel,
}

/// One platform-owned trait that owns its concrete status-message state and
/// platform delivery behavior. Implemented for each platform's `StatusMessage`
/// type; both implementations are reconstructible from stored request metadata
/// for startup recovery.
///
/// This is task ownership + delivery behavior only - the database `ackDelivery`
/// lease is the real delivery lock. The trait never decides ownership.
pub trait PlatformDelivery: Send + 'static {
    /// Update the status message text (edit/suppress per platform rules).
    /// Controls not listed in `controls` are removed from the message.
    fn update_status_message(
        &mut self,
        text: &str,
        controls: StatusControls,
    ) -> impl std::future::Future<Output = ()> + Send;
    /// Send a supplemental (non-status) message.
    fn send_supplemental_message(&self, text: &str)
    -> impl std::future::Future<Output = ()> + Send;
    fn delete_status_message(&self) -> impl std::future::Future<Output = ()> + Send;

    fn is_owner_request(&self) -> bool;
    fn copy_files_to_owner_dir(
        &self,
        files: &[DownloadedFile],
    ) -> impl std::future::Future<Output = Result<(), std::io::Error>> + Send;

    /// Group downloaded files into platform-sized attachment batches and upload
    /// each batch with the platform reply context. Returns one failure per
    /// file that failed to upload.
    fn send_batches(
        &self,
        files: &[DownloadedFile],
    ) -> impl std::future::Future<Output = Vec<UploadFailure>> + Send;
}

/// Process-local supervisor owning at most one task per request id. Prevents
/// duplicate local watchers from concurrent create responses, startup
/// recovery, and reconnect races. The key is removed when the task exits.
///
/// This is task ownership only; it is NOT the delivery lock and does not
/// replace the database `ackDelivery` mutation.
static SUPERVISOR: OnceLock<RequestSupervisor> = OnceLock::new();

pub struct RequestSupervisor {
    tasks: Mutex<HashMap<Arc<str>, JoinHandle<()>>>,
}

struct ForgetGuard(Arc<str>);

impl Drop for ForgetGuard {
    fn drop(&mut self) {
        let request_id = self.0.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            _ = handle.spawn(async move {
                supervisor().forget(&request_id).await;
            });
        }
    }
}

pub fn supervisor() -> &'static RequestSupervisor {
    SUPERVISOR.get_or_init(|| RequestSupervisor {
        tasks: Mutex::new(HashMap::new()),
    })
}

impl RequestSupervisor {
    /// Request a start for `request_id`. If a task is already running for that
    /// id, this is a no-op; otherwise spawn `task` and record its handle.
    /// The key is removed automatically when the task exits.
    pub async fn start<F>(&self, request_id: Arc<str>, task: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut tasks = self.tasks.lock().await;
        if tasks.contains_key(&request_id) {
            trace!(?request_id, "supervisor already has task for request");
            return;
        }
        let key_for_task = request_id.clone();
        let handle = tokio::spawn(async move {
            let _forget = ForgetGuard(key_for_task);
            task.await;
        });
        tasks.insert(request_id, handle);
    }

    async fn forget(&self, request_id: &Arc<str>) {
        let mut tasks = self.tasks.lock().await;
        tasks.remove(request_id);
    }
}

/// Run one supervised request task: open a per-request watch and drive it to
/// completion. `is_recovery` marks a startup/recovery task that found the row
/// already `delivering`; such a task stays subscribed through lease expiry
/// instead of exiting when it sees `Delivering` before claiming.
#[tracing::instrument(name = "bot-request-watch", skip_all, fields(?request_id))]
pub async fn watch_and_process<P>(
    rpc: Arc<RpcClient>,
    request_id: Arc<str>,
    mut platform: P,
    is_recovery: bool,
) where
    P: PlatformDelivery,
{
    let rpc = rpc.as_ref();
    let mut delivery_attempts = 0_usize;
    let mut stream_failures = 0_usize;

    loop {
        match open_watch(rpc, request_id.clone()).await {
            Ok(mut rx) => {
                let outcome = drive_watch(
                    &mut rx,
                    request_id.clone(),
                    &mut platform,
                    is_recovery,
                    &mut delivery_attempts,
                    rpc,
                )
                .await;
                match outcome {
                    WatchOutcome::Done | WatchOutcome::Closed => return,
                    WatchOutcome::Reopen => {
                        stream_failures = stream_failures.saturating_add(1);
                        backoff_after_error(stream_failures).await;
                    }
                    WatchOutcome::Reconnect => {
                        if let Err(e) = rpc.reconnect().await {
                            warn!(?e, ?request_id, "reconnect failed after watch close");
                        }
                        stream_failures = stream_failures.saturating_add(1);
                        backoff_after_error(stream_failures).await;
                    }
                }
            }
            Err(e) => {
                warn!(?e, ?request_id, "failed to open watch; reconnecting");
                if let Err(re) = rpc.reconnect().await {
                    warn!(?re, ?request_id, "reconnect failed after watch open error");
                }
                stream_failures = stream_failures.saturating_add(1);
                backoff_after_error(stream_failures).await;
            }
        }
    }
}

#[derive(Clone, Copy)]
enum WatchOutcome {
    /// Terminal state reached (Done/Failed/Unavailable): task exits.
    Done,
    /// Stream ended cleanly (Ok(None)) without a terminal state: exit.
    Closed,
    /// Reopen the request stream on the current healthy session.
    Reopen,
    /// Transport error: reconnect and reopen.
    Reconnect,
}

struct WatchState<'a, P>
where
    P: PlatformDelivery,
{
    rx: &'a mut Receiver<WorkRequestWatchEvent>,
    platform: &'a mut P,
    delivery_attempts: &'a mut usize,
    rpc: &'a RpcClient,
    is_recovery: bool,
}

async fn drive_watch<P>(
    rx: &mut Receiver<WorkRequestWatchEvent>,
    request_id: Arc<str>,
    platform: &mut P,
    is_recovery: bool,
    delivery_attempts: &mut usize,
    rpc: &RpcClient,
) -> WatchOutcome
where
    P: PlatformDelivery,
{
    let watch_id = rand::random::<u64>();
    let mut pending_event = None;
    let mut last_status_text = None;
    let mut state = WatchState {
        rx,
        platform,
        delivery_attempts,
        rpc,
        is_recovery,
    };

    loop {
        let mut event = match pending_event.take() {
            Some(event) => event,
            None => match state.rx.recv().await {
                Ok(Some(event)) => event,
                Ok(None) => return WatchOutcome::Closed,
                Err(e) => {
                    warn!(
                        ?e,
                        ?request_id,
                        watch_id,
                        "watch stream error; will reconnect"
                    );
                    return WatchOutcome::Reconnect;
                }
            },
        };
        let outcome_after_event = if is_passive_status_event(&event) {
            debounce_passive_event(
                state.rx,
                request_id.clone(),
                &mut event,
                &mut pending_event,
                watch_id,
            )
            .await
        } else {
            None
        };

        if let WorkRequestWatchEvent::Request(req) = &event
            && let Some(outcome) = handle_request_status(
                &mut state,
                request_id.clone(),
                req,
                &mut last_status_text,
                outcome_after_event,
            )
            .await
        {
            return outcome;
        }

        match event {
            WorkRequestWatchEvent::Request(_) => {}
            WorkRequestWatchEvent::Unavailable => {
                // non-owner or nonexistent (or deleted mid-watch).
                state.platform.delete_status_message().await;
                debug!(?request_id, watch_id, "watch unavailable; exiting task");
                return WatchOutcome::Done;
            }
            WorkRequestWatchEvent::Overloaded => {
                warn!(
                    ?request_id,
                    watch_id, "watch overloaded at central; reopening after backoff"
                );
                return WatchOutcome::Reopen;
            }
            WorkRequestWatchEvent::BackendError => {
                warn!(
                    ?request_id,
                    watch_id, "watch backend error; reopening after backoff"
                );
                return WatchOutcome::Reopen;
            }
        }

        if let Some(outcome) = outcome_after_event {
            return outcome;
        }
    }
}

async fn debounce_passive_event(
    rx: &mut Receiver<WorkRequestWatchEvent>,
    request_id: Arc<str>,
    event: &mut WorkRequestWatchEvent,
    pending_event: &mut Option<WorkRequestWatchEvent>,
    watch_id: u64,
) -> Option<WatchOutcome> {
    let deadline = Instant::now() + STATUS_UPDATE_DEBOUNCE;
    loop {
        match timeout_at(deadline, rx.recv()).await {
            Ok(Ok(Some(next))) if is_passive_status_event(&next) => *event = next,
            Ok(Ok(Some(next))) => {
                *pending_event = Some(next);
                return None;
            }
            Ok(Ok(None)) => return Some(WatchOutcome::Closed),
            Ok(Err(e)) => {
                warn!(
                    ?e,
                    ?request_id,
                    watch_id,
                    "watch stream error; will reconnect"
                );
                return Some(WatchOutcome::Reconnect);
            }
            Err(_) => return None,
        }
    }
}

async fn handle_request_status<P>(
    state: &mut WatchState<'_, P>,
    request_id: Arc<str>,
    req: &WorkRequest,
    last_status_text: &mut Option<ShownStatus>,
    outcome_after_event: Option<WatchOutcome>,
) -> Option<WatchOutcome>
where
    P: PlatformDelivery,
{
    match req.status() {
        WorkRequestStatus::Pending => {
            let message = if req.parked() {
                "Request is parked: every available worker refused it. It will be picked up if a \
                 worker that can handle it comes online; otherwise ask an admin to retry it."
            } else {
                "Request is waiting for processing..."
            };
            update_status_if_changed(
                state.platform,
                last_status_text,
                message,
                StatusControls::Cancel,
            )
            .await;
            None
        }
        WorkRequestStatus::InProgress(progress) => {
            handle_in_progress(
                state,
                request_id.clone(),
                progress,
                last_status_text,
                outcome_after_event,
            )
            .await
        }
        WorkRequestStatus::Delivering(_) => {
            if state.is_recovery {
                // startup/recovery task: stay subscribed through
                // lease expiry. The matching cleanup/release will
                // emit the waiting state, then we claim a fresh
                // attempt. Display recovery status.
                update_status_if_changed(
                    state.platform,
                    last_status_text,
                    "Recovering delivery (waiting for prior attempt to clear)...",
                    StatusControls::None,
                )
                .await;
                return None;
            }
            // a normal task that just lost an ack race: exit.
            debug!(?request_id, "request already delivering; exiting task");
            Some(WatchOutcome::Done)
        }
        WorkRequestStatus::Done(_) => {
            state.platform.delete_status_message().await;
            Some(WatchOutcome::Done)
        }
        WorkRequestStatus::Failed(failed) => {
            update_status_if_changed(
                state.platform,
                last_status_text,
                &format!("Request failed: {}", failed.reason),
                StatusControls::None,
            )
            .await;
            Some(WatchOutcome::Done)
        }
    }
}

async fn handle_in_progress<P>(
    state: &mut WatchState<'_, P>,
    request_id: Arc<str>,
    progress: &ProgressInfo,
    last_status_text: &mut Option<ShownStatus>,
    outcome_after_event: Option<WatchOutcome>,
) -> Option<WatchOutcome>
where
    P: PlatformDelivery,
{
    if !progress.waiting_for_requester {
        if let Some(message) = progress.message.as_ref() {
            update_status_if_changed(
                state.platform,
                last_status_text,
                message,
                StatusControls::Cancel,
            )
            .await;
        }
        // No overall task timeout here; passive observation.
        return outcome_after_event;
    }

    match claim_and_deliver(
        state.rx,
        request_id.clone(),
        state.platform,
        state.is_recovery,
        state.delivery_attempts,
        state.rpc,
    )
    .await
    {
        ClaimOutcome::Finished | ClaimOutcome::Unavailable => {
            state.platform.delete_status_message().await;
            Some(WatchOutcome::Done)
        }
        // Continue: reopen/continue the watch to obtain current state.
        ClaimOutcome::Continue => None,
        ClaimOutcome::Reopen => Some(WatchOutcome::Reopen),
        ClaimOutcome::Reconnect => Some(WatchOutcome::Reconnect),
        ClaimOutcome::Done => Some(WatchOutcome::Done),
    }
}

const fn is_passive_status_event(event: &WorkRequestWatchEvent) -> bool {
    let WorkRequestWatchEvent::Request(request) = event else {
        return false;
    };

    match request.status() {
        WorkRequestStatus::Pending => true,
        WorkRequestStatus::InProgress(progress) => !progress.waiting_for_requester,
        WorkRequestStatus::Delivering(_)
        | WorkRequestStatus::Done(_)
        | WorkRequestStatus::Failed(_) => false,
    }
}

struct ShownStatus {
    text: String,
    controls: StatusControls,
}

async fn update_status_if_changed<P>(
    platform: &mut P,
    last_status: &mut Option<ShownStatus>,
    text: &str,
    controls: StatusControls,
) where
    P: PlatformDelivery,
{
    if last_status
        .as_ref()
        .is_some_and(|last| last.text == text && last.controls == controls)
    {
        trace!("Skipping unchanged request status");
        return;
    }

    platform.update_status_message(text, controls).await;
    *last_status = Some(ShownStatus {
        text: text.to_string(),
        controls,
    });
}

/// Download the authoritative (post-ack) files and deliver them through the
/// platform, accumulating per-file failures as a user-visible notice. Must NOT
/// recover files from a pre-ack watch emission. Partial delivery errors are
/// reported to the user; the request is still completed afterwards.
#[tracing::instrument(name = "bot-delivery", skip_all, fields(?request_id))]
async fn download_and_deliver<P>(
    rpc: &RpcClient,
    request_id: Arc<str>,
    files: &[FileReference],
    platform: &mut P,
) where
    P: PlatformDelivery,
{
    if files.is_empty() {
        info!(?request_id, "no files to deliver");
        platform
            .update_status_message("Got no files back from worker", StatusControls::None)
            .await;
        return;
    }

    platform
        .update_status_message("Downloading media to bot...", StatusControls::None)
        .await;

    let concurrency_sem = Arc::new(tokio::sync::Semaphore::new(DOWNLOAD_CONCURRENCY));
    let peering = rpc.peering();
    let downloaded_futures = files.iter().enumerate().map(|(i, x)| {
        let concurrency_sem = concurrency_sem.clone();
        let peering = peering.clone();
        async move {
            let _permit = concurrency_sem.acquire().await?;
            let mut attempt = 0;
            loop {
                attempt += 1;
                let temp_file =
                    tokio::task::spawn_blocking(|| TempFile::new_with_prefix("downloader-bot-dl-"))
                        .await??;
                let tokio_file = tokio::fs::File::from(temp_file.try_clone_file()?);
                match x.download_into(&peering, tokio_file).await {
                    Ok(suggested_name) => {
                        debug!(
                            file_index = i,
                            attempts = attempt,
                            "downloaded file for delivery"
                        );
                        return Ok::<DownloadedFile, DeliveryDownloadError>(DownloadedFile {
                            file: temp_file,
                            suggested_name,
                        });
                    }
                    Err(e) if attempt <= FILE_DOWNLOAD_BACKOFF.len() => {
                        let delay = FILE_DOWNLOAD_BACKOFF[attempt - 1];
                        warn!(
                            file_index = i,
                            attempt,
                            ?delay,
                            error = ?e,
                            "file download failed; retrying"
                        );
                        tokio::time::sleep(delay).await;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
    });

    type DownloadResult = Result<DownloadedFile, DeliveryDownloadError>;
    let downloaded_results = downloaded_futures
        .collect::<FuturesUnordered<_>>()
        .collect::<Vec<DownloadResult>>()
        .await;

    let mut downloaded_files = Vec::new();
    let mut download_failures = Vec::new();
    for result in downloaded_results {
        match result {
            Ok(file) => downloaded_files.push(file),
            Err(error) => download_failures.push(error),
        }
    }

    // Copy to owner directory before uploading (preserves current behavior).
    if platform.is_owner_request()
        && let Err(e) = platform.copy_files_to_owner_dir(&downloaded_files).await
    {
        platform
            .send_supplemental_message(&format!("Failed to copy files: {e}"))
            .await;
    }

    let upload_failures = platform.send_batches(&downloaded_files).await;

    // The request is still completed afterwards (partial-delivery semantics).
    let mut errs = Vec::<String>::new();
    for err in download_failures {
        errs.push(format!("Failed to download file: {err}"));
    }
    for failure in upload_failures {
        warn!(path = ?failure.path, error = %failure.error, "Failed to upload file");
        errs.push(format!("Failed to upload file: {}", failure.error));
    }
    if !errs.is_empty() {
        let mut err_msg = String::new();
        for e in &errs {
            _ = write!(err_msg, "\n - {e}");
        }
        platform
            .send_supplemental_message(&format!("Failed to process some files:{err_msg}"))
            .await;
    }
}

async fn open_watch(
    rpc: &RpcClient,
    request_id: Arc<str>,
) -> Result<Receiver<WorkRequestWatchEvent>, irpc::Error> {
    let watch_id = rand::random::<u64>();
    rpc.work_request_wait(request_id, watch_id).await
}

async fn backoff_after_error(attempt: usize) {
    let base = Duration::from_millis(500)
        .saturating_mul(u32::try_from(1usize << attempt.min(5)).unwrap_or(u32::MAX));
    let base = base.min(Duration::from_secs(20));
    let jitter = rand::random_range(0..u64::try_from(base.as_millis()).unwrap_or(1).max(1));
    tokio::time::sleep(Duration::from_millis(jitter)).await;
}

use std::{
    collections::VecDeque,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use app_database::{
    Database,
    api::requests::{RequestInfoResponse, TakeResult as DbTakeResult},
};
use app_peer_comms::{
    irpc::channel::oneshot, message::v1::central::results::get_work_item_result::GetWorkItemResult,
    rpc::request::AdminParkedWorker,
};
use tokio::sync::{mpsc, watch};
use tracing::{debug, error, trace, warn};

use crate::cmd::central::components::metrics;

pub(super) struct Waiter {
    irpc_tx: oneshot::Sender<GetWorkItemResult>,
    authed_id: Arc<str>,
    session_id: u64,
    since: u64,
}

pub(super) struct Disconnect {
    session_id: u64,
}

pub(super) enum Cmd {
    Available(Arc<[RequestInfoResponse]>),
    GetWorkItem(Waiter),
    Disconnect(Disconnect),
    ListParked(oneshot::Sender<Vec<AdminParkedWorker>>),
}

pub struct SpawnedDistributor {
    pub distributor: WorkDistributor,
    pub join: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
pub struct WorkDistributor {
    cmd_tx: mpsc::Sender<Cmd>,
}

impl WorkDistributor {
    pub fn spawn(
        db: Arc<Database>,
        parked_workers: watch::Sender<Vec<Arc<str>>>,
    ) -> SpawnedDistributor {
        let (cmd_tx, cmd_rx) = mpsc::channel(256);
        let join = tokio::spawn(run(cmd_rx, db, parked_workers));
        SpawnedDistributor {
            distributor: Self { cmd_tx },
            join,
        }
    }

    pub async fn set_available(&self, items: Arc<[RequestInfoResponse]>) {
        if self.cmd_tx.send(Cmd::Available(items)).await.is_err() {
            warn!("WorkDistributor gone; dropping available-work snapshot");
        }
    }

    pub async fn park(
        &self,
        authed_id: Arc<str>,
        session_id: u64,
        irpc_tx: oneshot::Sender<GetWorkItemResult>,
    ) {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0));
        if let Err(err) = self
            .cmd_tx
            .send(Cmd::GetWorkItem(Waiter {
                irpc_tx,
                authed_id,
                session_id,
                since,
            }))
            .await
        {
            let Cmd::GetWorkItem(waiter) = err.0 else {
                return;
            };
            warn!("WorkDistributor gone; failing getWorkItem with BackendError");
            let _ = waiter.irpc_tx.send(GetWorkItemResult::BackendError).await;
        }
    }

    pub async fn disconnect(&self, session_id: u64) {
        if let Err(e) = self
            .cmd_tx
            .send(Cmd::Disconnect(Disconnect { session_id }))
            .await
        {
            warn!(?e, "WorkDistributor gone; dropping disconnect");
        }
    }

    pub async fn list_parked(&self) -> Option<Vec<AdminParkedWorker>> {
        let (tx, rx) = oneshot::channel();
        if self.cmd_tx.send(Cmd::ListParked(tx)).await.is_err() {
            warn!("WorkDistributor gone; failing list_parked");
            return None;
        }
        rx.await.ok()
    }
}

async fn run(
    mut rx: mpsc::Receiver<Cmd>,
    db: Arc<Database>,
    parked_workers: watch::Sender<Vec<Arc<str>>>,
) {
    let mut waiting = VecDeque::new();
    let mut available = Vec::new();

    while let Some(cmd) = rx.recv().await {
        let parked_before = waiting.len();
        match cmd {
            Cmd::Available(items) => {
                available = items.to_vec();
                distribute(&mut waiting, &mut available, &db).await;
            }
            Cmd::GetWorkItem(waiter) => {
                trace!(
                    available = available.len(),
                    parked = waiting.len(),
                    "getWorkItem"
                );
                if let Some(waiter) = hand_to(waiter, &mut available, &db).await {
                    waiting.push_back(waiter);
                    debug!(
                        parked = waiting.len(),
                        "Parked worker (no takeable item right now)"
                    );
                }
            }
            Cmd::Disconnect(Disconnect { session_id }) => {
                let before = waiting.len();
                waiting.retain(|w| w.session_id != session_id);
                let dropped = before - waiting.len();
                if dropped > 0 {
                    debug!(
                        session_id,
                        dropped, "Dropped parked waiter(s) on disconnect"
                    );
                }
            }
            Cmd::ListParked(tx) => {
                let parked = waiting
                    .iter()
                    .map(|w| AdminParkedWorker {
                        authed_id: w.authed_id.clone(),
                        since: w.since,
                    })
                    .collect::<Vec<AdminParkedWorker>>();
                let _ = tx.send(parked).await;
            }
        }
        // A command only adds or removes waiters. Distribution can requeue
        // the same waiter at the back when a take fails.
        if waiting.len() != parked_before {
            metrics::set_parked_workers(waiting.len());
            parked_workers.send_replace(waiting.iter().map(|w| w.authed_id.clone()).collect());
        }
    }

    let dropped = waiting.len();
    for waiter in waiting {
        warn!(
            ?waiter.authed_id,
            "Failing parked waiter on distributor shutdown with BackendError"
        );
        let _ = waiter.irpc_tx.send(GetWorkItemResult::BackendError).await;
    }
    if dropped > 0 {
        warn!(dropped, "Failed parked waiters on distributor exit");
    }
    warn!("WorkDistributor task exited");
}

async fn hand_to(
    waiter: Waiter,
    available: &mut Vec<RequestInfoResponse>,
    db: &Database,
) -> Option<Waiter> {
    let waiter = waiter;
    while let Some(pos) = available
        .iter()
        .position(|it| !it.refused_by.contains(&waiter.authed_id))
    {
        let item = available.remove(pos);
        let req_id = item.request_id.clone();
        let authed_id = waiter.authed_id.clone();

        match db
            .requests_take(req_id.clone(), authed_id.clone().into())
            .await
        {
            Ok(DbTakeResult::Ok(box_req)) => {
                let wr = match box_req.as_ref().try_into() {
                    Ok(w) => w,
                    Err(e) => {
                        error!(?e, ?req_id, "work request convert failed; releasing item");
                        let _ = db.requests_release(req_id, authed_id.into()).await;
                        continue;
                    }
                };
                if waiter
                    .irpc_tx
                    .send(GetWorkItemResult::Ok(Box::new(wr)))
                    .await
                    .is_err()
                {
                    warn!(?req_id, "Worker vanished during handoff; releasing item");
                    let _ = db.requests_release(req_id, authed_id.into()).await;
                }
                metrics::work_item_dispatched();
                return None;
            }
            Ok(
                DbTakeResult::RequestNotFound
                | DbTakeResult::RequestAlreadyTaken
                | DbTakeResult::RequestNotInProgress
                | DbTakeResult::RequestNotTakenByYou,
            ) => {
                debug!(?req_id, "take failed (race/done); trying next item");
            }
            Err(e) => {
                debug!(?e, ?req_id, "take request failed; trying next item");
            }
        }
    }
    Some(waiter)
}

async fn distribute(
    waiting: &mut VecDeque<Waiter>,
    available: &mut Vec<RequestInfoResponse>,
    db: &Database,
) {
    loop {
        if available.is_empty() || waiting.is_empty() {
            return;
        }
        let idx = waiting.iter().position(|w| {
            available
                .iter()
                .any(|it| !it.refused_by.contains(&w.authed_id))
        });
        let Some(idx) = idx else {
            return;
        };
        let waiter = waiting.remove(idx).expect("positioned index");
        if let Some(waiter) = hand_to(waiter, available, db).await {
            waiting.push_back(waiter);
            return;
        }
    }
}

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
};

use app_database::{
    api::{
        authed::{AuthedInfoResponse, NotAuthorizedResponse},
        requests::{
            AckDeliveryResult, CancelOwnResult, ClaimedDelivery, RequestInfoResponse,
            RequestStatus, RequestsAddOptions,
        },
    },
    entity::{
        accounts::Platform,
        authed::{AuthedForRole, AuthedId},
        requests::DeliveryAttemptId,
    },
};
use app_peer_comms::{
    IrohAcceptError as AcceptError, IrohConnection as Connection,
    IrohProtocolHandler as ProtocolHandler,
    irpc::{WithChannels, channel::oneshot},
    irpc_iroh,
    message::v1::{
        central::{
            results::{
                ack_delivery_result::{
                    ClaimedDelivery as WireClaimedDelivery, WorkRequestAckResult,
                },
                add_errors_result::{AddErrorsResult, AddErrorsResultStatus},
                cancel_result::WorkRequestCancelResult,
                complete_account_refresh_result::CompleteAccountRefreshResult,
                create_result::{
                    CreateResult, CreateResultBanned, CreateResultData, CreateResultRateLimited,
                },
                fail_delivery_result::WorkRequestFailDeliveryResult,
                fail_result::{FailResult, FailResultStatus},
                finish_delivery_result::WorkRequestFinishDeliveryResult,
                finish_result::FinishResult,
                get_account_refresh_item_result::GetAccountRefreshItemResult,
                get_work_item_result::GetWorkItemResult,
                move_to_waiting_for_requester_result::{
                    MoveToWaitingForRequesterResult, MoveToWaitingForRequesterResultStatus,
                },
                release_delivery_result::WorkRequestReleaseDeliveryResult,
                take_result::{FreeResult, FreeResultInfo},
                update_status_message_result::{
                    UpdateStatusMessageResult, UpdateStatusMessageResultStatus,
                },
            },
            work_assignment_event::WorkAssignmentEvent,
            work_request::request::{WorkRequest, WorkRequestError},
            work_request_snapshot::{WorkRequestSnapshot, WorkRequestSnapshotError},
            work_request_watch_event::WorkRequestWatchEvent,
        },
        common::{
            RequestId,
            file::{FileReference, FileReferenceError},
        },
    },
    rpc::{
        AuthResult, AuthedInfo, CentralProtocol, CentralRequest,
        request::{Capabilities, LogSettingsResult, SecretsResult},
    },
};
use futures::StreamExt;
use tokio::{sync::Semaphore, task::JoinHandle};
use tracing::{debug, error, info, instrument, warn};

use crate::cmd::central::components::{
    metrics,
    state::{AdmitDecision, Banned, NewSession, RateLimited, SharedCentralState},
};

const INFLIGHT_LIMIT: usize = 64;
/// Per-authed-id cap on concurrent request watches.
const MAX_WATCHES_PER_AUTHED: usize = 64;
/// Process-wide cap on concurrent request watches.
const MAX_WATCHES_GLOBAL: usize = 512;

static GLOBAL_WATCH_SEMAPHORE: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(MAX_WATCHES_GLOBAL)));

struct PerAuthedWatchState {
    semaphore: Arc<Semaphore>,
}

static PER_AUTHED_WATCH_SEMAPHORES: LazyLock<Mutex<HashMap<Arc<str>, Arc<PerAuthedWatchState>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Returns the shared watch-capacity state for an authed id, creating it on
/// first use. Each state holds at most `MAX_WATCHES_PER_AUTHED` permits.
fn per_authed_watch_state(authed_id: &Arc<str>) -> Arc<PerAuthedWatchState> {
    let mut map = PER_AUTHED_WATCH_SEMAPHORES
        .lock()
        .expect("per-authed watch semaphore map poisoned");
    map.entry(authed_id.clone())
        .or_insert_with(|| {
            Arc::new(PerAuthedWatchState {
                semaphore: Arc::new(Semaphore::new(MAX_WATCHES_PER_AUTHED)),
            })
        })
        .clone()
}

fn reclaim_per_authed_watch_state(authed_id: &Arc<str>, state: &Arc<PerAuthedWatchState>) {
    let mut map = PER_AUTHED_WATCH_SEMAPHORES
        .lock()
        .expect("per-authed watch semaphore map poisoned");
    if map
        .get(authed_id)
        .is_some_and(|current| Arc::ptr_eq(current, state) && Arc::strong_count(state) == 2)
    {
        map.remove(authed_id);
    }
}

#[derive(Clone, Debug)]
pub struct CentralRpcServer {
    state: SharedCentralState,
}

impl CentralRpcServer {
    #[must_use]
    pub const fn new(state: SharedCentralState) -> Self {
        Self { state }
    }
}

struct AwaitingAuth;

#[derive(Clone)]
struct Authenticated {
    session_id: u64,
    authed_id: Arc<str>,
    role: AuthedForRole,
}

struct AuthSuccess {
    session: Authenticated,
    info: AuthedInfo,
}

struct RpcConnection<'a, State> {
    server: &'a CentralRpcServer,
    conn: &'a Connection,
    state: State,
}

impl<State: Sync> RpcConnection<'_, State> {
    async fn read_request(&self) -> Option<CentralRequest> {
        match irpc_iroh::read_request::<CentralProtocol>(self.conn).await {
            Ok(msg) => msg,
            Err(e) => {
                debug!(?e, "irpc connection lost");
                None
            }
        }
    }
}

impl<'a> RpcConnection<'a, AwaitingAuth> {
    async fn authenticate(self) -> Option<RpcConnection<'a, Authenticated>> {
        let msg = self.read_request().await?;
        let CentralRequest::Auth(req) = msg else {
            self.conn.close(1u32.into(), b"unauthenticated");
            return None;
        };
        let WithChannels { inner, tx, .. } = req;
        let Some(auth) = self
            .server
            .handle_auth(inner.api_key, inner.capabilities, inner.version, self.conn)
            .await
        else {
            let _ = tx.send(AuthResult::Unauthorized).await;
            self.conn.close(1u32.into(), b"unauthorized");
            return None;
        };
        let _ = tx.send(AuthResult::Ok(auth.info)).await;
        info!(
            authed = ?auth.session.authed_id,
            role = %auth.session.role,
            "irpc connection authenticated"
        );
        Some(RpcConnection {
            server: self.server,
            conn: self.conn,
            state: auth.session,
        })
    }
}

impl RpcConnection<'_, Authenticated> {
    async fn serve(self) {
        let in_flight = Arc::new(Semaphore::new(INFLIGHT_LIMIT));
        while let Some(req) = self.read_request().await {
            if matches!(req, CentralRequest::Auth(_)) {
                self.conn.close(1u32.into(), b"already authenticated");
                break;
            }
            let permit = match in_flight.clone().acquire_owned().await {
                Ok(p) => p,
                Err(e) => {
                    warn!(?e, "in-flight semaphore closed");
                    break;
                }
            };
            let server = self.server.clone();
            let conn = self.conn.clone();
            let state = self.state.clone();
            tokio::spawn(async move {
                let _permit = permit;
                server.dispatch(req, state, conn).await;
            });
        }

        let id = self.state.session_id;
        self.server.state.distributor().disconnect(id).await;
        self.server.state.sessions.unregister(id);
    }
}

impl ProtocolHandler for CentralRpcServer {
    #[instrument(name = "irpc_conn", skip_all, fields(remote = tracing::field::Empty))]
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let remote = conn.remote_id();
        tracing::Span::current().record("remote", tracing::field::display(remote.fmt_short()));
        debug!("irpc connection accepted");

        let connection = RpcConnection {
            server: self,
            conn: &conn,
            state: AwaitingAuth,
        };
        if let Some(authenticated) = connection.authenticate().await {
            authenticated.serve().await;
        }
        let _ = conn.closed().await;
        Ok(())
    }
}

impl CentralRpcServer {
    async fn handle_auth(
        &self,
        api_key: Arc<str>,
        capabilities: Capabilities,
        version: String,
        conn: &Connection,
    ) -> Option<AuthSuccess> {
        let db = self.state.db();
        match db.authed_get_info_by_token(api_key).await {
            Ok(AuthedInfoResponse::Authorized(info)) => {
                let caps_json = serde_json::to_string(&capabilities).ok();
                let role = info.for_role;
                let session_id = self.state.sessions.register(NewSession {
                    authed_id: info.id.clone(),
                    conn: conn.clone(),
                    role: (&role).into(),
                    capabilities: caps_json,
                    version: Some(version),
                    expires_at: info.expires_at,
                });
                metrics::auth_ok();
                Some(AuthSuccess {
                    info: AuthedInfo {
                        id: info.id.clone(),
                        role: (&role).into(),
                        expires_at: info.expires_at,
                    },
                    session: Authenticated {
                        session_id,
                        authed_id: info.id,
                        role,
                    },
                })
            }
            Ok(AuthedInfoResponse::NotAuthorized(NotAuthorizedResponse { error })) => {
                warn!(%error, "irpc auth rejected");
                metrics::auth_unauthorized();
                None
            }
            Err(e) => {
                error!(?e, "irpc auth DB lookup failed");
                metrics::auth_unauthorized();
                None
            }
        }
    }

    #[expect(clippy::too_many_lines)]
    async fn dispatch(&self, req: CentralRequest, session: Authenticated, conn: Connection) {
        let Authenticated {
            session_id,
            authed_id,
            role,
        } = session;
        let is_worker = matches!(role, AuthedForRole::Worker);
        let is_bot = matches!(role, AuthedForRole::Bot);
        let is_admin = matches!(role, AuthedForRole::Admin);
        metrics::rpc_request();
        let db = self.state.db().clone();
        match req {
            CentralRequest::Auth(_) => unreachable!("Auth is handled in the accept loop"),
            CentralRequest::Heartbeat(r) => {
                let WithChannels { tx, .. } = r;
                let _ = tx.send(()).await;
            }
            CentralRequest::GetWorkItem(r) => {
                let WithChannels { tx, .. } = r;
                if !is_worker {
                    let _ = tx.send(GetWorkItemResult::Unauthorized).await;
                    return;
                }
                self.state
                    .distributor()
                    .park(authed_id, session_id, tx)
                    .await;
            }
            CentralRequest::RefuseWorkItem(r) => {
                let WithChannels { inner, tx, .. } = r;
                let result = refuse_work_item(
                    &db,
                    is_worker,
                    authed_id,
                    inner.request_id,
                    "No reason given (worker predates refusal reasons)",
                    &[],
                )
                .await;
                let _ = tx.send(result).await;
            }
            CentralRequest::RefuseWorkItemWithReason(r) => {
                let WithChannels { inner, tx, .. } = r;
                let result = refuse_work_item(
                    &db,
                    is_worker,
                    authed_id,
                    inner.request_id,
                    &inner.reason,
                    &inner.details,
                )
                .await;
                let _ = tx.send(result).await;
            }
            CentralRequest::WorkRequestFree(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_worker {
                    let _ = tx
                        .send(FreeResult::Unauthorized(FreeResultInfo { request_id }))
                        .await;
                    return;
                }
                match db.requests_free(request_id.clone(), authed_id.into()).await {
                    Ok(db_result) => {
                        let _ = tx.send(FreeResult::from((request_id, db_result))).await;
                    }
                    Err(e) => {
                        error!(?e, "free work request failed");
                        let _ = tx
                            .send(FreeResult::BackendError(FreeResultInfo { request_id }))
                            .await;
                    }
                }
            }
            CentralRequest::WorkRequestUpdateStatus(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_worker {
                    let _ = tx
                        .send(UpdateStatusMessageResult {
                            request_id,
                            result: UpdateStatusMessageResultStatus::Unauthorized,
                        })
                        .await;
                    return;
                }
                match db
                    .requests_update_status_message(
                        request_id.clone(),
                        authed_id.into(),
                        inner.message.as_ref(),
                    )
                    .await
                {
                    Ok(db_result) => {
                        let _ = tx
                            .send(UpdateStatusMessageResult::from((request_id, db_result)))
                            .await;
                    }
                    Err(e) => {
                        error!(?e, "update status message failed");
                        let _ = tx
                            .send(UpdateStatusMessageResult {
                                request_id,
                                result: UpdateStatusMessageResultStatus::BackendError,
                            })
                            .await;
                    }
                }
            }
            CentralRequest::WorkRequestAddErrors(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_worker {
                    let _ = tx
                        .send(AddErrorsResult {
                            request_id,
                            result: AddErrorsResultStatus::Unauthorized,
                        })
                        .await;
                    return;
                }
                match db
                    .requests_add_errors(request_id.clone(), authed_id.into(), inner.errors)
                    .await
                {
                    Ok(db_result) => {
                        let _ = tx
                            .send(AddErrorsResult::from((request_id, db_result)))
                            .await;
                    }
                    Err(e) => {
                        error!(?e, "add errors failed");
                        let _ = tx
                            .send(AddErrorsResult {
                                request_id,
                                result: AddErrorsResultStatus::BackendError,
                            })
                            .await;
                    }
                }
            }
            CentralRequest::WorkRequestMoveToWaiting(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_worker {
                    let _ = tx
                        .send(MoveToWaitingForRequesterResult {
                            request_id,
                            result: MoveToWaitingForRequesterResultStatus::Unauthorized,
                        })
                        .await;
                    return;
                }
                let files_data = inner
                    .files_data
                    .into_iter()
                    .map(std::convert::Into::into)
                    .collect();
                match db
                    .requests_move_to_waiting_for_requester(
                        request_id.clone(),
                        authed_id.into(),
                        files_data,
                    )
                    .await
                {
                    Ok(db_result) => {
                        let _ = tx
                            .send(MoveToWaitingForRequesterResult::from((
                                request_id, db_result,
                            )))
                            .await;
                    }
                    Err(e) => {
                        error!(?e, "move to waiting failed");
                        let _ = tx
                            .send(MoveToWaitingForRequesterResult {
                                request_id,
                                result: MoveToWaitingForRequesterResultStatus::BackendError,
                            })
                            .await;
                    }
                }
            }
            CentralRequest::WorkRequestFail(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_worker {
                    let _ = tx
                        .send(FailResult {
                            request_id,
                            result: FailResultStatus::Unauthorized,
                        })
                        .await;
                    return;
                }
                match db
                    .requests_fail(request_id.clone(), authed_id.into(), inner.reason.as_ref())
                    .await
                {
                    Ok(db_result) => {
                        let _ = tx.send(FailResult::from((request_id, db_result))).await;
                    }
                    Err(e) => {
                        error!(?e, "fail work request failed");
                        let _ = tx
                            .send(FailResult {
                                request_id,
                                result: FailResultStatus::BackendError,
                            })
                            .await;
                    }
                }
            }
            CentralRequest::WorkRequestMake(r) => {
                let WithChannels { inner, tx, .. } = r;
                if !is_bot {
                    let _ = tx.send(CreateResult::Unauthorized).await;
                    return;
                }
                if let Some(mgr) = self.state.restrictions.load_full() {
                    match mgr.check(inner.ordered_by.as_ref(), inner.ordered_in.as_ref()) {
                        AdmitDecision::Allow => {}
                        AdmitDecision::Banned(Banned { reason }) => {
                            let _ = tx
                                .send(CreateResult::Banned(CreateResultBanned { reason }))
                                .await;
                            return;
                        }
                        AdmitDecision::RateLimited(RateLimited { retry_after }) => {
                            let _ = tx
                                .send(CreateResult::RateLimited(CreateResultRateLimited {
                                    retry_after,
                                }))
                                .await;
                            return;
                        }
                    }
                }
                match db
                    .requests_add(
                        authed_id.into(),
                        inner.info,
                        RequestsAddOptions {
                            metadata: inner.metadata,
                            idempotency_key: inner.idempotency_key,
                            ordered_by: inner.ordered_by,
                            ordered_in: inner.ordered_in,
                        },
                    )
                    .await
                {
                    Ok(resp) => {
                        let wire = CreateResult::Ok(CreateResultData { id: resp.id });
                        let _ = tx.send(wire).await;
                    }
                    Err(e) => {
                        error!(?e, "create work request failed");
                        let _ = tx.send(CreateResult::BackendError).await;
                    }
                }
            }
            CentralRequest::AccountsUpsert(r) => {
                let WithChannels { inner, tx, .. } = r;
                if !is_bot {
                    let _ = tx
                        .send(app_peer_comms::rpc::request::AccountsUpsertResult {
                            users: 0,
                            places: 0,
                        })
                        .await;
                    return;
                }
                match db.accounts_upsert(&inner.users, &inner.places).await {
                    Ok(result) => {
                        let _ = tx
                            .send(app_peer_comms::rpc::request::AccountsUpsertResult {
                                users: result.users,
                                places: result.places,
                            })
                            .await;
                    }
                    Err(e) => {
                        error!(?e, "accounts upsert failed");
                        let _ = tx
                            .send(app_peer_comms::rpc::request::AccountsUpsertResult {
                                users: 0,
                                places: 0,
                            })
                            .await;
                    }
                }
            }
            CentralRequest::GetAccountRefreshItem(r) => {
                let WithChannels { inner, tx, .. } = r;
                if !is_bot {
                    let _ = tx.send(GetAccountRefreshItemResult::Unauthorized).await;
                    return;
                }
                let platform = match inner.platform.parse::<Platform>() {
                    Ok(p) => p,
                    Err(e) => {
                        error!(?e, platform = %inner.platform, "invalid platform on GetAccountRefreshItem");
                        let _ = tx.send(GetAccountRefreshItemResult::BackendError).await;
                        return;
                    }
                };
                get_account_refresh_item(&db, tx, authed_id, platform).await;
            }
            CentralRequest::CompleteAccountRefresh(r) => {
                let WithChannels { inner, tx, .. } = r;
                if !is_bot {
                    let _ = tx.send(CompleteAccountRefreshResult::Unauthorized).await;
                    return;
                }
                match db
                    .requests_complete_account_refresh(inner.request_id.clone(), authed_id.into())
                    .await
                {
                    Ok(db_result) => {
                        let _ = tx.send(CompleteAccountRefreshResult::from(db_result)).await;
                    }
                    Err(e) => {
                        error!(?e, "completeAccountRefresh failed");
                        let _ = tx.send(CompleteAccountRefreshResult::BackendError).await;
                    }
                }
            }
            CentralRequest::WorkRequestComplete(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_bot {
                    let _ = tx.send(FinishResult::Unauthorized).await;
                    return;
                }
                match db.requests_finish(request_id, authed_id.into()).await {
                    Ok(db_result) => {
                        let _ = tx.send(FinishResult::from(db_result)).await;
                    }
                    Err(e) => {
                        error!(?e, "complete work request failed");
                        let _ = tx.send(FinishResult::BackendError).await;
                    }
                }
            }
            CentralRequest::WorkRequestGetMineInProgress(r) => {
                let WithChannels { tx, .. } = r;
                if !is_bot {
                    warn!(role = %role, "non-bot requested WorkRequestGetMineInProgress; sending error frame");
                    let _ = tx
                        .send(snapshot_error(WorkRequestSnapshotError::Unauthorized))
                        .await;
                    return;
                }
                spawn_watch_mine_in_progress(self.state.clone(), tx, authed_id, conn);
            }
            CentralRequest::WorkRequestWait(r) => {
                let WithChannels { inner, tx, .. } = r;
                if !is_bot {
                    let _ = tx.send(WorkRequestWatchEvent::Unavailable).await;
                    return;
                }
                spawn_watch_request(
                    self.state.clone(),
                    tx,
                    inner.request_id,
                    inner.watch_id,
                    authed_id,
                    conn,
                );
            }
            CentralRequest::WorkRequestListMineInProgress(r) => {
                let WithChannels { tx, .. } = r;
                if !is_bot {
                    let _ = tx
                        .send(snapshot_error(WorkRequestSnapshotError::Unauthorized))
                        .await;
                    return;
                }
                tokio::spawn(list_mine_in_progress(db.clone(), tx, authed_id));
            }
            CentralRequest::WorkRequestAck(r) => {
                let WithChannels { inner, tx, .. } = r;
                if !is_bot {
                    let _ = tx.send(WorkRequestAckResult::Unauthorized).await;
                    return;
                }
                ack_delivery(&db, tx, inner.request_id, authed_id).await;
            }
            CentralRequest::WorkRequestFinishDelivery(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_bot {
                    let _ = tx.send(WorkRequestFinishDeliveryResult::Unauthorized).await;
                    return;
                }
                match db
                    .requests_finish_delivery(
                        request_id,
                        authed_id.into(),
                        inner.delivery_attempt_id.into(),
                    )
                    .await
                {
                    Ok(app_database::api::requests::FinishDeliveryResult::Ok) => {
                        let _ = tx.send(WorkRequestFinishDeliveryResult::Ok).await;
                    }
                    Ok(app_database::api::requests::FinishDeliveryResult::NotDelivering) => {
                        let _ = tx
                            .send(WorkRequestFinishDeliveryResult::NotDelivering)
                            .await;
                    }
                    Ok(app_database::api::requests::FinishDeliveryResult::StaleAttempt) => {
                        let _ = tx.send(WorkRequestFinishDeliveryResult::StaleAttempt).await;
                    }
                    Ok(app_database::api::requests::FinishDeliveryResult::RequestNotFound) => {
                        let _ = tx.send(WorkRequestFinishDeliveryResult::NotFound).await;
                    }
                    Ok(
                        app_database::api::requests::FinishDeliveryResult::RequestNotSubmittedByYou,
                    ) => {
                        let _ = tx.send(WorkRequestFinishDeliveryResult::Unauthorized).await;
                    }
                    Err(e) => {
                        error!(?e, "finish delivery failed");
                        let _ = tx.send(WorkRequestFinishDeliveryResult::BackendError).await;
                    }
                }
            }
            CentralRequest::WorkRequestFailDelivery(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_bot {
                    let _ = tx.send(WorkRequestFailDeliveryResult::Unauthorized).await;
                    return;
                }
                match db
                    .requests_fail_delivery(
                        request_id,
                        authed_id.into(),
                        inner.delivery_attempt_id.into(),
                        inner.reason.as_ref(),
                    )
                    .await
                {
                    Ok(app_database::api::requests::FailDeliveryResult::Failed) => {
                        let _ = tx.send(WorkRequestFailDeliveryResult::Failed).await;
                    }
                    Ok(app_database::api::requests::FailDeliveryResult::NotDelivering) => {
                        let _ = tx.send(WorkRequestFailDeliveryResult::NotDelivering).await;
                    }
                    Ok(app_database::api::requests::FailDeliveryResult::StaleAttempt) => {
                        let _ = tx.send(WorkRequestFailDeliveryResult::StaleAttempt).await;
                    }
                    Ok(app_database::api::requests::FailDeliveryResult::RequestNotFound) => {
                        let _ = tx.send(WorkRequestFailDeliveryResult::NotFound).await;
                    }
                    Ok(
                        app_database::api::requests::FailDeliveryResult::RequestNotSubmittedByYou,
                    ) => {
                        let _ = tx.send(WorkRequestFailDeliveryResult::Unauthorized).await;
                    }
                    Err(e) => {
                        error!(?e, "fail delivery failed");
                        let _ = tx.send(WorkRequestFailDeliveryResult::BackendError).await;
                    }
                }
            }
            CentralRequest::WorkRequestReleaseDelivery(r) => {
                let WithChannels { inner, tx, .. } = r;
                let request_id = inner.request_id.clone();
                if !is_bot {
                    let _ = tx
                        .send(WorkRequestReleaseDeliveryResult::Unauthorized)
                        .await;
                    return;
                }
                match db
                    .requests_release_delivery(
                        request_id,
                        authed_id.into(),
                        inner.delivery_attempt_id.into(),
                    )
                    .await
                {
                    Ok(app_database::api::requests::ReleaseDeliveryResult::Released) => {
                        let _ = tx.send(WorkRequestReleaseDeliveryResult::Released).await;
                    }
                    Ok(app_database::api::requests::ReleaseDeliveryResult::NotDelivering) => {
                        let _ = tx.send(WorkRequestReleaseDeliveryResult::NotDelivering).await;
                    }
                    Ok(app_database::api::requests::ReleaseDeliveryResult::StaleAttempt) => {
                        let _ = tx.send(WorkRequestReleaseDeliveryResult::StaleAttempt).await;
                    }
                    Ok(app_database::api::requests::ReleaseDeliveryResult::RequestNotFound) => {
                        let _ = tx.send(WorkRequestReleaseDeliveryResult::NotFound).await;
                    }
                    Ok(app_database::api::requests::ReleaseDeliveryResult::RequestNotSubmittedByYou) => {
                        let _ = tx.send(WorkRequestReleaseDeliveryResult::Unauthorized).await;
                    }
                    Err(e) => {
                        error!(?e, "release delivery failed");
                        let _ = tx.send(WorkRequestReleaseDeliveryResult::BackendError).await;
                    }
                }
            }
            CentralRequest::GetCapabilities(r) => {
                let WithChannels { tx, .. } = r;
                let summary = self.state.sessions.worker_capabilities();
                let _ = tx.send(summary).await;
            }
            CentralRequest::AdminListSessions(r) => {
                let WithChannels { tx, .. } = r;
                if !is_admin {
                    let _ = tx
                        .send(app_peer_comms::rpc::request::AdminSessionsResult::Unauthorized)
                        .await;
                    return;
                }
                let sessions = self.state.sessions.list();
                let _ = tx
                    .send(app_peer_comms::rpc::request::AdminSessionsResult::Ok(
                        sessions,
                    ))
                    .await;
            }
            CentralRequest::AdminListParkedWorkers(r) => {
                let WithChannels { tx, .. } = r;
                if !is_admin {
                    let _ = tx
                        .send(app_peer_comms::rpc::request::AdminParkedWorkersResult::Unauthorized)
                        .await;
                    return;
                }
                match self.state.distributor().list_parked().await {
                    Some(workers) => {
                        let _ = tx
                            .send(app_peer_comms::rpc::request::AdminParkedWorkersResult::Ok(
                                workers,
                            ))
                            .await;
                    }
                    None => {
                        let _ = tx
                            .send(
                                app_peer_comms::rpc::request::AdminParkedWorkersResult::Unauthorized,
                            )
                            .await;
                    }
                }
            }
            CentralRequest::WorkRequestCancel(r) => {
                let WithChannels { inner, tx, .. } = r;
                if !is_bot {
                    let _ = tx.send(WorkRequestCancelResult::Unauthorized).await;
                    return;
                }
                cancel_own_request(&db, tx, inner.request_id, authed_id).await;
            }
            CentralRequest::WorkRequestWatchAssignment(r) => {
                let WithChannels { inner, tx, .. } = r;
                if !is_worker {
                    let _ = tx.send(WorkAssignmentEvent::Unauthorized).await;
                    return;
                }
                tokio::spawn(watch_assignment(
                    db.clone(),
                    tx,
                    inner.request_id,
                    authed_id,
                    conn,
                ));
            }
            CentralRequest::GetLogSettings(r) => {
                let WithChannels { tx, .. } = r;
                let result = self
                    .state
                    .log_settings_for(&role)
                    .await
                    .map_or(LogSettingsResult::Unauthorized, LogSettingsResult::Ok);
                let _ = tx.send(result).await;
            }
            CentralRequest::GetSecrets(r) => {
                let WithChannels { tx, .. } = r;
                let result = match role {
                    AuthedForRole::Worker => {
                        let entries = self.state.secrets.read().await;
                        SecretsResult::Ok(
                            entries
                                .iter()
                                .map(|s| app_peer_comms::rpc::request::SecretEntry {
                                    name: s.name.clone(),
                                    value: s.value.clone(),
                                    allowed_users: s.allowed_users.clone(),
                                    allowed_places: s.allowed_places.clone(),
                                })
                                .collect(),
                        )
                    }
                    AuthedForRole::Bot | AuthedForRole::Admin => SecretsResult::Unauthorized,
                };
                let _ = tx.send(result).await;
            }
        }
    }
}

fn spawn_watch_mine_in_progress(
    state: SharedCentralState,
    tx: app_peer_comms::irpc::channel::mpsc::Sender<WorkRequestSnapshot>,
    authed_id: Arc<str>,
    conn: Connection,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let stream = match state.db().requests_watch_mine_in_progress(authed_id).await {
            Ok(s) => s,
            Err(e) => {
                error!(?e, "watch mine in progress subscribe failed");
                return;
            }
        };

        tokio::pin!(stream);
        loop {
            tokio::select! {
                biased;
                closed = conn.closed() => {
                    debug!(?closed, "Watch client disconnected; ending stream");
                    return;
                }
                emission = stream.next() => {
                    let Some(emission) = emission else { return; };
                    match emission {
                        Ok(list) => {
                            let snapshot = match snapshot_from_rows(&list) {
                                Ok(snapshot) => snapshot,
                                Err(e) => {
                                    error!(?e, "work request convert failed");
                                    snapshot_error(WorkRequestSnapshotError::BackendError)
                                }
                            };
                            if tx.send(snapshot).await.is_err() {
                                return;
                            }
                        }
                        Err(e) => warn!(?e, "watch mine in progress emission error"),
                    }
                }
            }
        }
    })
}

fn snapshot_error(error: WorkRequestSnapshotError) -> WorkRequestSnapshot {
    WorkRequestSnapshot {
        requests: Arc::from([]),
        error: Some(error),
    }
}

fn snapshot_from_rows(
    list: &[RequestInfoResponse],
) -> Result<WorkRequestSnapshot, WorkRequestError> {
    let requests = list
        .iter()
        .map(std::convert::TryInto::<WorkRequest>::try_into)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(WorkRequestSnapshot {
        requests: requests.into(),
        error: None,
    })
}

async fn list_mine_in_progress(
    db: Arc<app_database::Database>,
    tx: oneshot::Sender<WorkRequestSnapshot>,
    authed_id: Arc<str>,
) {
    match db.requests_get_mine_in_progress(authed_id).await {
        Ok(list) => {
            let snapshot = match snapshot_from_rows(&list) {
                Ok(snapshot) => snapshot,
                Err(e) => {
                    error!(?e, "list mine in progress convert failed");
                    snapshot_error(WorkRequestSnapshotError::BackendError)
                }
            };
            let _ = tx.send(snapshot).await;
        }
        Err(e) => {
            error!(?e, "list mine in progress failed");
            let _ = tx
                .send(snapshot_error(WorkRequestSnapshotError::BackendError))
                .await;
        }
    }
}

async fn get_account_refresh_item(
    db: &app_database::Database,
    tx: oneshot::Sender<GetAccountRefreshItemResult>,
    authed_id: Arc<str>,
    platform: Platform,
) {
    match db.requests_get_available_account_refresh(platform).await {
        Ok(items) => {
            for item in items.iter() {
                match account_refresh_take(db, &authed_id, &item.request_id).await {
                    AccountRefreshTake::Delivered(wr) => {
                        let _ = tx.send(GetAccountRefreshItemResult::Ok(wr)).await;
                        return;
                    }
                    AccountRefreshTake::Skipped => {}
                    AccountRefreshTake::Fatal => {
                        let _ = tx.send(GetAccountRefreshItemResult::BackendError).await;
                        return;
                    }
                }
            }
            let _ = tx.send(GetAccountRefreshItemResult::NoWork).await;
        }
        Err(e) => {
            error!(?e, "getAvailableAccountRefresh failed");
            let _ = tx.send(GetAccountRefreshItemResult::BackendError).await;
        }
    }
}

enum AccountRefreshTake {
    Delivered(Box<WorkRequest>),
    Skipped,
    Fatal,
}

/// Take one account-refresh row for the bot and convert it to the wire form.
/// `Fatal` means the take failed and the caller must report a backend error
/// and stop.
async fn account_refresh_take(
    db: &app_database::Database,
    authed_id: &Arc<str>,
    req_id: &RequestId,
) -> AccountRefreshTake {
    match db
        .requests_take(req_id.clone(), authed_id.clone().into())
        .await
    {
        Ok(app_database::api::requests::TakeResult::Ok(box_req)) => {
            let Ok(wr) = box_req.as_ref().try_into() else {
                error!(?req_id, "account refresh convert failed; releasing");
                let _ = db
                    .requests_free(req_id.clone(), authed_id.clone().into())
                    .await;
                return AccountRefreshTake::Skipped;
            };
            AccountRefreshTake::Delivered(Box::new(wr))
        }
        Ok(_) => AccountRefreshTake::Skipped,
        Err(e) => {
            error!(?e, "account refresh take failed");
            AccountRefreshTake::Fatal
        }
    }
}

async fn cancel_own_request(
    db: &app_database::Database,
    tx: oneshot::Sender<WorkRequestCancelResult>,
    request_id: RequestId,
    authed_id: Arc<str>,
) {
    let result = match db
        .requests_cancel_own(request_id, authed_id.into(), "Cancelled by the requester")
        .await
    {
        Ok(CancelOwnResult::Cancelled) => WorkRequestCancelResult::Cancelled,
        Ok(CancelOwnResult::AlreadyFinished) => WorkRequestCancelResult::AlreadyFinished,
        Ok(CancelOwnResult::RequestNotFound) => WorkRequestCancelResult::NotFound,
        Ok(CancelOwnResult::RequestNotSubmittedByYou) => WorkRequestCancelResult::Unauthorized,
        Err(e) => {
            error!(?e, "cancel own request failed");
            WorkRequestCancelResult::BackendError
        }
    };
    let _ = tx.send(result).await;
}

async fn ack_delivery(
    db: &app_database::Database,
    tx: oneshot::Sender<WorkRequestAckResult>,
    request_id: RequestId,
    authed_id: Arc<str>,
) {
    match db
        .requests_ack_delivery(request_id.clone(), authed_id.clone().into())
        .await
    {
        Ok(AckDeliveryResult::Claimed(ClaimedDelivery {
            delivery_attempt_id,
            files_data,
        })) => {
            ack_delivery_claimed(
                db,
                tx,
                request_id,
                authed_id,
                delivery_attempt_id,
                files_data,
            )
            .await;
        }
        Ok(AckDeliveryResult::NotWaitingForRequester) => {
            let _ = tx.send(WorkRequestAckResult::NotWaitingForRequester).await;
        }
        Ok(AckDeliveryResult::AlreadyDelivering) => {
            let _ = tx.send(WorkRequestAckResult::AlreadyDelivering).await;
        }
        Ok(AckDeliveryResult::RequestNotFound) => {
            let _ = tx.send(WorkRequestAckResult::NotFound).await;
        }
        Ok(AckDeliveryResult::RequestNotSubmittedByYou) => {
            let _ = tx.send(WorkRequestAckResult::Unauthorized).await;
        }
        Err(e) => {
            error!(?e, "ack delivery failed");
            let _ = tx.send(WorkRequestAckResult::BackendError).await;
        }
    }
}

async fn ack_delivery_claimed(
    db: &app_database::Database,
    tx: oneshot::Sender<WorkRequestAckResult>,
    request_id: RequestId,
    authed_id: Arc<str>,
    delivery_attempt_id: String,
    files_data: Option<String>,
) {
    let files = match decode_files_data(files_data.as_deref()) {
        Ok(files) => files,
        Err(e) => {
            // Decoding failed after a claim: the lease is now active but
            // un-deliverable. Release that exact attempt before reporting a
            // backend error so we do not strand a lease we cannot fulfill.
            error!(
                ?e,
                "decode files data after claim failed; releasing attempt"
            );
            let attempt = DeliveryAttemptId::from(delivery_attempt_id);
            let _ = db
                .requests_release_delivery(request_id, authed_id.into(), attempt)
                .await;
            let _ = tx.send(WorkRequestAckResult::BackendError).await;
            return;
        }
    };
    let _ = tx
        .send(WorkRequestAckResult::Claimed(WireClaimedDelivery {
            delivery_attempt_id: delivery_attempt_id.into(),
            files: files.into(),
        }))
        .await;
}

async fn refuse_work_item(
    db: &app_database::Database,
    is_worker: bool,
    authed_id: Arc<str>,
    request_id: app_peer_comms::message::v1::common::RequestId,
    reason: &str,
    details: &[Arc<str>],
) -> FreeResult {
    if !is_worker {
        return FreeResult::Unauthorized(FreeResultInfo { request_id });
    }
    debug!(?request_id, ?authed_id, reason, "worker refused work item");
    match db
        .requests_refuse(
            request_id.clone(),
            AuthedId::from(authed_id),
            reason,
            details,
        )
        .await
    {
        Ok(db_result) => (request_id, db_result).into(),
        Err(e) => {
            error!(?e, "refuse work request failed");
            FreeResult::BackendError(FreeResultInfo { request_id })
        }
    }
}

/// Decode the `filesData` JSON string stored on a delivering row into typed
/// wire file references. An empty/absent payload decodes to an empty list.
/// Used only when mapping a successful `ackDelivery` claim to the wire result.
#[derive(Debug, thiserror::Error)]
enum DecodeFilesDataError {
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    FileReference(#[from] FileReferenceError),
}

fn decode_files_data(files_data: Option<&str>) -> Result<Vec<FileReference>, DecodeFilesDataError> {
    let raw = files_data.unwrap_or("[]");
    let db_files = serde_json::from_str::<
        Vec<app_database::entity::requests::file_reference::FileReference>,
    >(raw)?;
    Ok(db_files
        .into_iter()
        .map(std::convert::TryInto::<FileReference>::try_into)
        .collect::<Result<Vec<_>, _>>()?)
}

/// Spawn a per-request watch task that holds both the global and per-authed
/// capacity permits for its lifetime. Forwards requester-scoped Convex
/// emissions as `WorkRequestWatchEvent::Request`, and terminates on receiver
/// drop (`tx.closed()`), connection close, stream end, or stream error.
struct WatchPermits {
    _global: tokio::sync::OwnedSemaphorePermit,
    _authed: tokio::sync::OwnedSemaphorePermit,
}

/// Workers run one item at a time, so unlike bot watches this needs no
/// capacity limits.
async fn watch_assignment(
    db: Arc<app_database::Database>,
    tx: app_peer_comms::irpc::channel::mpsc::Sender<WorkAssignmentEvent>,
    request_id: RequestId,
    worker_id: Arc<str>,
    conn: Connection,
) {
    let stream = match db
        .requests_watch_assigned_to(request_id.clone(), worker_id.into())
        .await
    {
        Ok(s) => s,
        Err(e) => {
            error!(?e, ?request_id, "assignment watch subscribe failed");
            let _ = tx.send(WorkAssignmentEvent::BackendError).await;
            return;
        }
    };

    tokio::pin!(stream);
    let mut confirmed = false;
    loop {
        let emission = tokio::select! {
            biased;
            _ = conn.closed() => return,
            () = tx.closed() => return,
            emission = stream.next() => emission,
        };

        let event = match emission {
            None => return,
            Some(Ok(true)) if confirmed => continue,
            Some(Ok(true)) => {
                confirmed = true;
                WorkAssignmentEvent::Assigned
            }
            Some(Ok(false)) => WorkAssignmentEvent::Revoked,
            Some(Err(e)) => {
                warn!(?e, ?request_id, "assignment watch emission error");
                WorkAssignmentEvent::BackendError
            }
        };

        debug!(?request_id, ?event, "assignment watch event");
        let _ = tx.send(event).await;
        if event != WorkAssignmentEvent::Assigned {
            return;
        }
    }
}

#[expect(clippy::significant_drop_tightening)]
fn spawn_watch_request(
    state: SharedCentralState,
    tx: app_peer_comms::irpc::channel::mpsc::Sender<WorkRequestWatchEvent>,
    request_id: RequestId,
    watch_id: u64,
    authed_id: Arc<str>,
    conn: Connection,
) -> JoinHandle<()> {
    let global_sem = GLOBAL_WATCH_SEMAPHORE.clone();
    let authed_state = per_authed_watch_state(&authed_id);
    tokio::spawn(async move {
        // Acquire capacity up front. If either pool is exhausted, tell the
        // client it is overloaded and close the stream without subscribing.
        // The permits are held for the whole task lifetime (the `run_watch`
        // block borrows them) and released on return.
        let authed_permit = match authed_state.semaphore.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                warn!(watch_id, "per-authed watch capacity exhausted");
                let _ = tx.send(WorkRequestWatchEvent::Overloaded).await;
                return;
            }
        };
        let global_permit = match global_sem.try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                warn!(watch_id, "global watch capacity exhausted");
                drop(authed_permit);
                let _ = tx.send(WorkRequestWatchEvent::Overloaded).await;
                return;
            }
        };
        let permits = WatchPermits {
            _global: global_permit,
            _authed: authed_permit,
        };
        run_watch(WatchRequest {
            state,
            tx,
            request_id,
            watch_id,
            authed_id: authed_id.clone(),
            conn,
            permits,
        })
        .await;
        reclaim_per_authed_watch_state(&authed_id, &authed_state);
    })
}

struct WatchRequest {
    state: SharedCentralState,
    tx: app_peer_comms::irpc::channel::mpsc::Sender<WorkRequestWatchEvent>,
    request_id: RequestId,
    watch_id: u64,
    authed_id: Arc<str>,
    conn: Connection,
    permits: WatchPermits,
}

async fn run_watch(watch: WatchRequest) {
    let WatchRequest {
        state,
        tx,
        request_id,
        watch_id,
        authed_id,
        conn,
        permits: _permits,
    } = watch;
    // Initial requester-scoped lookup. Unavailable covers both non-owner
    // and nonexistent requests so an authenticated bot cannot probe ids.
    let initial = match state
        .db()
        .requests_get_mine_by_id(request_id.clone(), authed_id.clone().into())
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => {
            let _ = tx.send(WorkRequestWatchEvent::Unavailable).await;
            return;
        }
        Err(e) => {
            error!(?e, watch_id, "watch request initial lookup failed");
            let _ = tx.send(WorkRequestWatchEvent::BackendError).await;
            return;
        }
    };
    let mut parked_workers = state.parked_workers.subscribe();
    let mut row = initial;
    let mut last_parked = is_parked(&row, &parked_workers.borrow_and_update());
    if let Err(e) = send_request(&tx, &row, last_parked).await {
        error!(?e, watch_id, "watch request initial conversion failed");
        let _ = tx.send(WorkRequestWatchEvent::BackendError).await;
        return;
    }

    let stream = match state
        .db()
        .requests_watch_mine_by_id(request_id, authed_id.into())
        .await
    {
        Ok(s) => s,
        Err(e) => {
            error!(?e, watch_id, "watch request subscribe failed");
            let _ = tx.send(WorkRequestWatchEvent::BackendError).await;
            return;
        }
    };

    tokio::pin!(stream);
    loop {
        let row_changed = tokio::select! {
            biased;
            closed = conn.closed() => {
                debug!(?closed, watch_id, "watch request client disconnected");
                return;
            }
            // Receiver dropped while the connection stays up: the irpc remote
            // sender resolves `closed()` when the client resets its receiver.
            // Prompt permit release does not wait for an emission.
            () = tx.closed() => {
                debug!(watch_id, "watch request receiver dropped");
                return;
            }
            emission = stream.next() => {
                let Some(emission) = emission else { return; };
                match emission {
                    Ok(Some(updated)) => {
                        row = updated;
                        true
                    }
                    // null from the requester-scoped query: the row no longer
                    // belongs to this bot (or was deleted). Non-disclosing.
                    Ok(None) => {
                        let _ = tx.send(WorkRequestWatchEvent::Unavailable).await;
                        return;
                    }
                    Err(e) => {
                        warn!(?e, watch_id, "watch request emission error");
                        // End the stream after a Convex watch error rather
                        // than spinning on repeated errors.
                        let _ = tx.send(WorkRequestWatchEvent::BackendError).await;
                        return;
                    }
                }
            }
            Ok(()) = parked_workers.changed(),
                if matches!(row.status, RequestStatus::Pending) && !row.refused_by.is_empty() => false,
        };
        let parked = is_parked(&row, &parked_workers.borrow_and_update());
        if row_changed || parked != last_parked {
            if let Err(e) = send_request(&tx, &row, parked).await {
                error!(?e, watch_id, "watch request conversion failed");
                let _ = tx.send(WorkRequestWatchEvent::BackendError).await;
                return;
            }
            last_parked = parked;
        }
    }
}

fn is_parked(row: &RequestInfoResponse, workers: &[Arc<str>]) -> bool {
    matches!(row.status, RequestStatus::Pending)
        && !workers.is_empty()
        && workers.iter().all(|worker| row.refused_by.contains(worker))
}

async fn send_request(
    tx: &app_peer_comms::irpc::channel::mpsc::Sender<WorkRequestWatchEvent>,
    row: &RequestInfoResponse,
    parked: bool,
) -> Result<(), app_peer_comms::message::v1::central::work_request::request::WorkRequestError> {
    let mut work_request = WorkRequest::try_from(row)?;
    work_request.parked = parked;
    let _ = tx.send(WorkRequestWatchEvent::Request(work_request)).await;
    Ok(())
}

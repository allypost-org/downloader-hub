use std::{future::Future, pin::Pin, sync::Arc};

use app_database::entity::accounts::{AccountPlace, AccountUser, Platform};
use app_peer_comms::message::v1::central::{
    results::{
        complete_account_refresh_result::CompleteAccountRefreshResult,
        get_account_refresh_item_result::GetAccountRefreshItemResult,
    },
    work_request::{WorkRequest, WorkRequestInfo},
};
use tracing::{error, info, warn};

use crate::peering::rpc::{RpcClient, WorkRequestFailParams};

pub type UserFetchFut<E> = Pin<Box<dyn Future<Output = Result<AccountUser, E>> + Send>>;
pub type PlaceFetchFut<E> = Pin<Box<dyn Future<Output = Result<AccountPlace, E>> + Send>>;

pub async fn run_refresh_loop<E: std::fmt::Display>(
    rpc: Arc<RpcClient>,
    platform: Platform,
    fetch_user: impl Fn(&str) -> UserFetchFut<E> + Send + Sync,
    fetch_place: impl Fn(&str) -> PlaceFetchFut<E> + Send + Sync,
) {
    let poll_interval = std::time::Duration::from_secs(5);
    loop {
        match rpc.account_refresh_item(platform).await {
            Ok(GetAccountRefreshItemResult::Ok(work)) => {
                process_one(&rpc, *work, &fetch_user, &fetch_place).await;
            }
            Ok(GetAccountRefreshItemResult::NoWork) => {
                tokio::time::sleep(poll_interval).await;
            }
            Ok(GetAccountRefreshItemResult::BackendError) => {
                warn!("account_refresh_item backend error; backing off");
                tokio::time::sleep(poll_interval).await;
            }
            Ok(GetAccountRefreshItemResult::Unauthorized) => {
                error!("bot unauthorized for account refresh; stopping loop");
                return;
            }
            Err(e) => {
                warn!(?e, "account_refresh_item failed; backing off");
                tokio::time::sleep(poll_interval).await;
            }
        }
    }
}

async fn process_one<E: std::fmt::Display>(
    rpc: &RpcClient,
    work: WorkRequest,
    fetch_user: &(impl Fn(&str) -> UserFetchFut<E> + Sync),
    fetch_place: &(impl Fn(&str) -> PlaceFetchFut<E> + Sync),
) {
    let request_id = work.request_id();
    let WorkRequestInfo::RefreshAccountInfo(payload) = work.info().clone() else {
        warn!(%request_id, "account refresh worker got non-refresh item; freeing");
        let _ = rpc.work_request_free(request_id.clone()).await;
        return;
    };

    let mut users = Vec::new();
    let mut places = Vec::new();
    let mut errors = Vec::new();

    for user_ref in &payload.users {
        match fetch_user(&user_ref.id).await {
            Ok(user) => users.push(user),
            Err(e) => errors.push(format!("user {}: {e}", user_ref.id)),
        }
    }

    for place_ref in &payload.places {
        match fetch_place(&place_ref.id).await {
            Ok(place) => places.push(place),
            Err(e) => errors.push(format!("place {}: {e}", place_ref.id)),
        }
    }

    if !errors.is_empty()
        && let Err(e) = rpc
            .work_request_add_errors(request_id.clone(), errors.clone())
            .await
    {
        warn!(?e, %request_id, "failed to record account refresh errors");
    }

    if users.is_empty() && places.is_empty() {
        let reason = errors
            .first()
            .cloned()
            .unwrap_or_else(|| "no account metadata fetched".to_string());
        if let Err(e) = rpc
            .work_request_fail(WorkRequestFailParams {
                request_id: request_id.clone(),
                reason: reason.into(),
            })
            .await
        {
            warn!(?e, %request_id, "failed to fail account refresh request");
        }
        return;
    }

    if let Err(e) = rpc.accounts_upsert(users, places).await {
        error!(?e, %request_id, "accounts_upsert failed during refresh");
        if let Err(fail_err) = rpc
            .work_request_fail(WorkRequestFailParams {
                request_id: request_id.clone(),
                reason: format!("accounts upsert failed: {e}").into(),
            })
            .await
        {
            warn!(?fail_err, %request_id, "failed to fail account refresh after upsert error");
        }
        return;
    }

    match rpc.complete_account_refresh(request_id.clone()).await {
        Ok(CompleteAccountRefreshResult::Ok) => {
            info!(%request_id, "account refresh request completed");
        }
        Ok(other) => {
            warn!(?other, %request_id, "complete_account_refresh rejected");
        }
        Err(e) => {
            error!(?e, %request_id, "complete_account_refresh rpc failed");
        }
    }
}

use std::{collections::HashMap, convert::Into, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    Database, DatabaseError, DatabaseRequest,
    api::{
        accounts::{place_ref_value, user_ref_value},
        functions,
        request::Query,
    },
    entity::{
        accounts::{AccountPlaceRef, AccountUserRef, Platform},
        authed::AuthedId,
        requests::{DeliveryAttemptId, file_reference::FileReference, request_info::RequestInfo},
    },
    error::ResponseError,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestIdResponse {
    #[serde(rename = "requestId")]
    pub id: Arc<str>,
}

#[derive(Debug)]
pub struct RequestsAddOptions {
    pub metadata: HashMap<String, String>,
    pub idempotency_key: Option<String>,
    pub ordered_by: Option<AccountUserRef>,
    pub ordered_in: Option<AccountPlaceRef>,
}

impl Database {
    pub async fn requests_add<T>(
        &self,
        requester_id: AuthedId,
        info: T,
        options: RequestsAddOptions,
    ) -> Result<RequestIdResponse, DatabaseError>
    where
        T: Into<RequestInfo>,
    {
        let info = info.into();
        let work_kind = match info.work_kind() {
            crate::entity::requests::request_info::WorkKind::AccountRefresh => {
                Some(crate::entity::requests::request_info::WorkKind::AccountRefresh)
            }
            crate::entity::requests::request_info::WorkKind::Download => None,
        };

        let RequestsAddOptions {
            metadata,
            idempotency_key,
            ordered_by,
            ordered_in,
        } = options;

        let mut req = DatabaseRequest::new(functions::requests::ADD)
            .with_arg(
                "info",
                serde_json::to_string(&info).map_err(DatabaseError::SerializeToString)?,
            )
            .with_arg("requesterId", requester_id.as_str())
            .with_arg(
                "metadata",
                convex::Value::Object(metadata.into_iter().map(|(k, v)| (k, v.into())).collect()),
            )
            .with_arg("idempotencyKey", idempotency_key);
        if let Some(work_kind) = work_kind {
            req = req.with_arg("workKind", work_kind.as_str());
        }
        if let Some(ordered_by) = ordered_by {
            req = req.with_arg("orderedBy", user_ref_value(&ordered_by));
        }
        if let Some(ordered_in) = ordered_in {
            req = req.with_arg("orderedIn", place_ref_value(&ordered_in));
        }
        req.mutate(self).await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestInfoResponse {
    #[serde(rename = "requestId", alias = "_id")]
    pub request_id: Arc<str>,
    pub requester: Arc<str>,
    #[serde(deserialize_with = "RequestInfo::deserialize_db")]
    pub info: RequestInfo,
    #[serde(default)]
    pub metadata: HashMap<String, String>,
    pub status: RequestStatus,
    #[serde(default)]
    pub errors: Arc<[Arc<str>]>,
    #[serde(rename = "refusedBy", default)]
    pub refused_by: Arc<[Arc<str>]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusals: Option<Arc<[RequestRefusal]>>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    #[serde(with = "crate::helpers::serde::bigint")]
    pub last_modified: u64,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub ordered_by: Option<AccountUserRef>,
    #[serde(default)]
    pub ordered_in: Option<AccountPlaceRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestRefusal {
    pub by: Arc<str>,
    #[serde(with = "crate::helpers::serde::bigint")]
    pub at: u64,
    pub reason: Arc<str>,
    #[serde(default)]
    pub details: Arc<[Arc<str>]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InProgressStatus {
    #[serde(with = "crate::helpers::serde::bigint")]
    pub since: u64,
    pub by: String,
    pub message: Option<String>,
    pub waiting_for_requester: Option<bool>,
    pub files_data: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveringStatus {
    #[serde(with = "crate::helpers::serde::bigint")]
    pub since: u64,
    #[serde(with = "crate::helpers::serde::bigint")]
    pub worker_since: u64,
    pub worker_by: String,
    pub claimed_by: String,
    pub delivery_attempt_id: String,
    pub message: Option<String>,
    pub files_data: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoneStatus {
    #[serde(with = "crate::helpers::serde::bigint")]
    pub at: u64,
    pub by: String,
    #[serde(default)]
    pub delivered_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedStatus {
    #[serde(with = "crate::helpers::serde::bigint")]
    pub at: u64,
    pub by: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(tag = "Type")]
pub enum RequestStatus {
    Pending,
    InProgress(InProgressStatus),
    Delivering(DeliveringStatus),
    Done(DoneStatus),
    Failed(FailedStatus),
}

impl Database {
    pub async fn requests_get_first_available(
        &self,
    ) -> Result<Option<RequestInfoResponse>, DatabaseError> {
        DatabaseRequest::new(functions::requests::GET_FIRST_AVAILABLE)
            .query(self)
            .await
    }

    pub async fn requests_watch_first_available(
        &self,
    ) -> Result<
        impl futures::stream::Stream<Item = Result<Option<RequestInfoResponse>, ResponseError>>,
        DatabaseError,
    > {
        DatabaseRequest::new(functions::requests::GET_FIRST_AVAILABLE)
            .watch_query(self)
            .await
    }
}

impl Database {
    pub async fn requests_watch_all_available(
        &self,
    ) -> Result<
        impl futures::stream::Stream<Item = Result<Arc<[RequestInfoResponse]>, ResponseError>>,
        DatabaseError,
    > {
        DatabaseRequest::new(functions::requests::GET_ALL_AVAILABLE)
            .watch_query(self)
            .await
    }
}

impl Database {
    pub async fn requests_get_all_available(
        &self,
    ) -> Result<Arc<[RequestInfoResponse]>, DatabaseError> {
        DatabaseRequest::new(functions::requests::GET_ALL_AVAILABLE)
            .query(self)
            .await
    }

    pub async fn requests_get_available_account_refresh(
        &self,
        platform: Platform,
    ) -> Result<Arc<[RequestInfoResponse]>, DatabaseError> {
        DatabaseRequest::new(functions::requests::GET_AVAILABLE_ACCOUNT_REFRESH)
            .with_arg("platform", platform.as_str())
            .query(self)
            .await
    }
}

impl Database {
    pub async fn requests_get(
        &self,
        request_id: Arc<str>,
    ) -> Result<Option<RequestInfoResponse>, DatabaseError> {
        DatabaseRequest::new(functions::requests::GET)
            .with_arg("requestId", request_id.as_ref())
            .query(self)
            .await
    }

    pub async fn requests_watch(
        &self,
        request_id: Arc<str>,
    ) -> Result<
        impl futures::stream::Stream<Item = Result<Option<RequestInfoResponse>, ResponseError>>,
        DatabaseError,
    > {
        DatabaseRequest::new(functions::requests::GET)
            .with_arg("requestId", request_id.as_ref())
            .watch_query(self)
            .await
    }

    pub async fn requests_get_mine_by_id(
        &self,
        request_id: Arc<str>,
        requester_id: AuthedId,
    ) -> Result<Option<RequestInfoResponse>, DatabaseError> {
        DatabaseRequest::new(functions::requests::GET_MINE_BY_ID)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("requesterId", requester_id.as_str())
            .query(self)
            .await
    }

    pub async fn requests_watch_mine_by_id(
        &self,
        request_id: Arc<str>,
        requester_id: AuthedId,
    ) -> Result<
        impl futures::stream::Stream<Item = Result<Option<RequestInfoResponse>, ResponseError>>,
        DatabaseError,
    > {
        DatabaseRequest::new(functions::requests::GET_MINE_BY_ID)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("requesterId", requester_id.as_str())
            .watch_query(self)
            .await
    }

    pub async fn requests_watch_assigned_to(
        &self,
        request_id: Arc<str>,
        worker_id: AuthedId,
    ) -> Result<impl futures::stream::Stream<Item = Result<bool, ResponseError>>, DatabaseError>
    {
        DatabaseRequest::new(functions::request_control::IS_ASSIGNED_TO)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("workerId", worker_id.as_str())
            .watch_query(self)
            .await
    }

    pub async fn requests_watch_mine_in_progress(
        &self,
        authed_id: Arc<str>,
    ) -> Result<
        impl futures::stream::Stream<Item = Result<Arc<[RequestInfoResponse]>, ResponseError>>,
        DatabaseError,
    > {
        DatabaseRequest::new(functions::requests::GET_MINE_IN_PROGRESS)
            .with_arg("authedId", authed_id.as_ref())
            .watch_query(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum TakeResult {
    RequestNotFound,
    RequestAlreadyTaken,
    RequestNotInProgress,
    RequestNotTakenByYou,
    Ok(Box<RequestInfoResponse>),
}
impl Database {
    pub async fn requests_take(
        &self,
        request_id: Arc<str>,
        taker_id: AuthedId,
    ) -> Result<TakeResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::TAKE)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("takerId", taker_id.as_str())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum FreeResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    Ok,
}
impl Database {
    pub async fn requests_free(
        &self,
        request_id: Arc<str>,
        taker_id: AuthedId,
    ) -> Result<FreeResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::FREE)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("takerId", taker_id.as_str())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum RefuseResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    Ok,
}
impl Database {
    pub async fn requests_refuse(
        &self,
        request_id: Arc<str>,
        taker_id: AuthedId,
        reason: &str,
        details: &[Arc<str>],
    ) -> Result<RefuseResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::REFUSE)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("takerId", taker_id.as_str())
            .with_arg("reason", reason)
            .with_arg(
                "details",
                convex::Value::Array(
                    details
                        .iter()
                        .map(|d| convex::Value::from(d.as_ref()))
                        .collect(),
                ),
            )
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum ReleaseResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    Ok,
}
impl Database {
    pub async fn requests_release(
        &self,
        request_id: Arc<str>,
        taker_id: AuthedId,
    ) -> Result<ReleaseResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::RELEASE)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("takerId", taker_id.as_str())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum ClearRefusalsResult {
    RequestNotFound,
    Ok,
}
impl Database {
    pub async fn requests_clear_refusals(
        &self,
        request_id: Arc<str>,
    ) -> Result<ClearRefusalsResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::CLEAR_REFUSALS)
            .with_arg("requestId", request_id.as_ref())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum UpdateStatusMessageResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    Ok,
}
impl Database {
    pub async fn requests_update_status_message(
        &self,
        request_id: Arc<str>,
        authed_id: AuthedId,
        message: &str,
    ) -> Result<UpdateStatusMessageResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::UPDATE_STATUS_MESSAGE)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("authedId", authed_id.as_str())
            .with_arg("statusMessage", message)
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum AddErrorsResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    Ok,
}
impl Database {
    pub async fn requests_add_errors(
        &self,
        request_id: Arc<str>,
        authed_id: AuthedId,
        errors: Vec<String>,
    ) -> Result<AddErrorsResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::ADD_ERRORS)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("authedId", authed_id.as_str())
            .with_arg(
                "errors",
                errors
                    .into_iter()
                    .map(Into::into)
                    .collect::<Vec<convex::Value>>(),
            )
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum MoveToWaitingForRequesterResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    Ok,
}
impl Database {
    pub async fn requests_move_to_waiting_for_requester(
        &self,
        request_id: Arc<str>,
        authed_id: AuthedId,
        files_data: Vec<FileReference>,
    ) -> Result<MoveToWaitingForRequesterResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::MOVE_TO_WAITING_FOR_REQUESTER)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("authedId", authed_id.as_str())
            .with_arg(
                "filesData",
                serde_json::to_string(&files_data).map_err(DatabaseError::SerializeToString)?,
            )
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum FailResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    #[serde(rename_all = "camelCase")]
    Ok(FailOk),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailOk {
    pub requester_id: Arc<str>,
    pub reason: String,
}
impl Database {
    pub async fn requests_fail(
        &self,
        request_id: Arc<str>,
        taker_id: AuthedId,
        reason: &str,
    ) -> Result<FailResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::FAIL)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("authedId", taker_id.as_str())
            .with_arg("reason", reason)
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum FinishResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotSubmittedByYou,
    Ok,
}
impl Database {
    pub async fn requests_finish(
        &self,
        request_id: Arc<str>,
        requester_id: AuthedId,
    ) -> Result<FinishResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::FINISH)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("requesterId", requester_id.as_str())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum CompleteAccountRefreshResult {
    RequestNotFound,
    RequestNotInProgress,
    RequestNotTakenByYou,
    WrongWorkKind,
    Ok,
}
impl Database {
    pub async fn requests_complete_account_refresh(
        &self,
        request_id: Arc<str>,
        taker_id: AuthedId,
    ) -> Result<CompleteAccountRefreshResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::COMPLETE_ACCOUNT_REFRESH)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("takerId", taker_id.as_str())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum AckDeliveryResult {
    RequestNotFound,
    RequestNotSubmittedByYou,
    NotWaitingForRequester,
    AlreadyDelivering,
    #[serde(rename_all = "camelCase")]
    Claimed(ClaimedDelivery),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimedDelivery {
    pub delivery_attempt_id: String,
    #[serde(default)]
    pub files_data: Option<String>,
}
impl Database {
    pub async fn requests_ack_delivery(
        &self,
        request_id: Arc<str>,
        requester_id: AuthedId,
    ) -> Result<AckDeliveryResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::ACK_DELIVERY)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("requesterId", requester_id.as_str())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum FinishDeliveryResult {
    RequestNotFound,
    RequestNotSubmittedByYou,
    NotDelivering,
    StaleAttempt,
    Ok,
}
impl Database {
    pub async fn requests_finish_delivery(
        &self,
        request_id: Arc<str>,
        requester_id: AuthedId,
        delivery_attempt_id: DeliveryAttemptId,
    ) -> Result<FinishDeliveryResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::FINISH_DELIVERY)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("requesterId", requester_id.as_str())
            .with_arg("deliveryAttemptId", delivery_attempt_id.as_str())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum FailDeliveryResult {
    RequestNotFound,
    RequestNotSubmittedByYou,
    NotDelivering,
    StaleAttempt,
    Failed,
}
impl Database {
    pub async fn requests_fail_delivery(
        &self,
        request_id: Arc<str>,
        requester_id: AuthedId,
        delivery_attempt_id: DeliveryAttemptId,
        reason: &str,
    ) -> Result<FailDeliveryResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::FAIL_DELIVERY)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("requesterId", requester_id.as_str())
            .with_arg("deliveryAttemptId", delivery_attempt_id.as_str())
            .with_arg("reason", reason)
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum ReleaseDeliveryResult {
    RequestNotFound,
    RequestNotSubmittedByYou,
    NotDelivering,
    StaleAttempt,
    Released,
}
impl Database {
    pub async fn requests_release_delivery(
        &self,
        request_id: Arc<str>,
        requester_id: AuthedId,
        delivery_attempt_id: DeliveryAttemptId,
    ) -> Result<ReleaseDeliveryResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::RELEASE_DELIVERY)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("requesterId", requester_id.as_str())
            .with_arg("deliveryAttemptId", delivery_attempt_id.as_str())
            .mutate(self)
            .await
    }
}

impl Database {
    pub async fn requests_get_mine_in_progress(
        &self,
        authed_id: Arc<str>,
    ) -> Result<Arc<[RequestInfoResponse]>, DatabaseError> {
        DatabaseRequest::new(functions::requests::GET_MINE_IN_PROGRESS)
            .with_arg("authedId", authed_id.as_ref())
            .query(self)
            .await
    }
}

/// Paginated response from `requests:getByStatus`. The frontend walks pages
/// via `continue_cursor`; `is_done` becomes true once the end is reached.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestsByStatusPage {
    pub page: Arc<[RequestInfoResponse]>,
    pub is_done: bool,
    pub continue_cursor: Arc<str>,
}

impl Database {
    pub async fn requests_get_by_status(
        &self,
        status_type: RequestStatusType,
        limit: Option<i64>,
        cursor: Option<Arc<str>>,
    ) -> Result<RequestsByStatusPage, DatabaseError> {
        let req = status_by_status_request(status_type, limit, cursor);
        req.query(self).await
    }

    pub async fn requests_get_by_ordered_by(
        &self,
        platform: crate::entity::accounts::Platform,
        id: &str,
        status_type: Option<RequestStatusType>,
        limit: Option<i64>,
        cursor: Option<Arc<str>>,
    ) -> Result<RequestsByStatusPage, DatabaseError> {
        let req = by_ordered_by_request(platform, id, status_type, limit, cursor);
        req.query(self).await
    }

    pub async fn requests_get_by_ordered_in(
        &self,
        platform: crate::entity::accounts::Platform,
        id: &str,
        status_type: Option<RequestStatusType>,
        limit: Option<i64>,
        cursor: Option<Arc<str>>,
    ) -> Result<RequestsByStatusPage, DatabaseError> {
        let req = by_ordered_in_request(platform, id, status_type, limit, cursor);
        req.query(self).await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestRequestChange {
    /// Null when there are no requests yet.
    #[serde(default, with = "crate::helpers::serde::bigint::option")]
    pub last_modified: Option<u64>,
}

impl Database {
    /// Watch the latest `lastModified` across all requests. Used by the admin
    /// live-stream as a "request data changed" ping. Emits `null` when there
    /// are no requests.
    pub async fn requests_watch_latest_change(
        &self,
    ) -> Result<
        impl futures::stream::Stream<Item = Result<LatestRequestChange, ResponseError>>,
        DatabaseError,
    > {
        DatabaseRequest::new(functions::requests::GET_LATEST_CHANGE)
            .watch_query(self)
            .await
    }

    pub async fn requests_start_backfill_ordered_refs(
        &self,
    ) -> Result<BackfillStarted, DatabaseError> {
        DatabaseRequest::new(functions::requests::START_BACKFILL_ORDERED_REFS)
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackfillStarted {
    pub started: bool,
}

fn status_by_status_request(
    status_type: RequestStatusType,
    limit: Option<i64>,
    cursor: Option<Arc<str>>,
) -> DatabaseRequest<Query> {
    let mut req = DatabaseRequest::new(functions::requests::GET_BY_STATUS)
        .with_arg("statusType", status_type.as_str());
    if let Some(limit) = limit
        && limit > 0
    {
        req = req.with_arg("limit", limit);
    }
    if let Some(cursor) = cursor {
        req = req.with_arg("cursor", cursor.as_ref());
    }
    req
}

fn by_ordered_by_request(
    platform: crate::entity::accounts::Platform,
    id: &str,
    status_type: Option<RequestStatusType>,
    limit: Option<i64>,
    cursor: Option<Arc<str>>,
) -> DatabaseRequest<Query> {
    let mut req = DatabaseRequest::new(functions::requests::GET_BY_ORDERED_BY)
        .with_arg("platform", platform.as_str())
        .with_arg("id", id);
    if let Some(status_type) = status_type {
        req = req.with_arg("statusType", status_type.as_str());
    }
    if let Some(limit) = limit
        && limit > 0
    {
        req = req.with_arg("limit", limit);
    }
    if let Some(cursor) = cursor {
        req = req.with_arg("cursor", cursor.as_ref());
    }
    req
}

fn by_ordered_in_request(
    platform: crate::entity::accounts::Platform,
    id: &str,
    status_type: Option<RequestStatusType>,
    limit: Option<i64>,
    cursor: Option<Arc<str>>,
) -> DatabaseRequest<Query> {
    let mut req = DatabaseRequest::new(functions::requests::GET_BY_ORDERED_IN)
        .with_arg("platform", platform.as_str())
        .with_arg("id", id);
    if let Some(status_type) = status_type {
        req = req.with_arg("statusType", status_type.as_str());
    }
    if let Some(limit) = limit
        && limit > 0
    {
        req = req.with_arg("limit", limit);
    }
    if let Some(cursor) = cursor {
        req = req.with_arg("cursor", cursor.as_ref());
    }
    req
}

#[derive(Debug, Clone, Copy)]
pub enum RequestStatusType {
    Pending,
    InProgress,
    Delivering,
    Done,
    Failed,
}

impl RequestStatusType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "inProgress",
            Self::Delivering => "delivering",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestCounts {
    #[serde(with = "crate::helpers::serde::bigint")]
    pub pending: u64,
    #[serde(with = "crate::helpers::serde::bigint")]
    pub in_progress: u64,
    #[serde(with = "crate::helpers::serde::bigint")]
    pub delivering: u64,
    #[serde(with = "crate::helpers::serde::bigint")]
    pub done: u64,
    #[serde(with = "crate::helpers::serde::bigint")]
    pub failed: u64,
}

impl Database {
    pub async fn requests_counts(&self) -> Result<RequestCounts, DatabaseError> {
        DatabaseRequest::new(functions::requests::COUNTS)
            .query(self)
            .await
    }

    pub async fn requests_watch_counts(
        &self,
    ) -> Result<
        impl futures::stream::Stream<Item = Result<RequestCounts, ResponseError>>,
        DatabaseError,
    > {
        DatabaseRequest::new(functions::requests::COUNTS)
            .watch_query(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum RetryResult {
    RequestNotFound,
    RequestNotRetryable,
    Ok,
}
impl Database {
    pub async fn requests_retry(&self, request_id: Arc<str>) -> Result<RetryResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::RETRY)
            .with_arg("requestId", request_id.as_ref())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum CancelResult {
    RequestNotFound,
    Ok,
}
impl Database {
    pub async fn requests_cancel(
        &self,
        request_id: Arc<str>,
        by: AuthedId,
    ) -> Result<CancelResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::CANCEL)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("by", by.as_str())
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum CancelOwnResult {
    RequestNotFound,
    RequestNotSubmittedByYou,
    AlreadyFinished,
    Cancelled,
}
impl Database {
    pub async fn requests_cancel_own(
        &self,
        request_id: Arc<str>,
        requester_id: AuthedId,
        reason: &str,
    ) -> Result<CancelOwnResult, DatabaseError> {
        DatabaseRequest::new(functions::request_control::CANCEL_OWN)
            .with_arg("requestId", request_id.as_ref())
            .with_arg("requesterId", requester_id.as_str())
            .with_arg("reason", reason)
            .mutate(self)
            .await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum RemoveResult {
    RequestNotFound,
    Ok,
}
impl Database {
    pub async fn requests_remove(
        &self,
        request_id: Arc<str>,
    ) -> Result<RemoveResult, DatabaseError> {
        DatabaseRequest::new(functions::requests::REMOVE)
            .with_arg("requestId", request_id.as_ref())
            .mutate(self)
            .await
    }
}

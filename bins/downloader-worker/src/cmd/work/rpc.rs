use std::sync::Arc;

use app_peer_comms::{
    IrohEndpointAddr, PeeringEndpoint, irpc,
    message::v1::central::{
        results::{
            add_errors_result::AddErrorsResult, fail_result::FailResult,
            get_work_item_result::GetWorkItemResult,
            move_to_waiting_for_requester_result::MoveToWaitingForRequesterResult,
            take_result::FreeResult, update_status_message_result::UpdateStatusMessageResult,
        },
        work_assignment_event::WorkAssignmentEvent,
    },
    rpc::{AuthenticateError, AuthenticatedClient, AuthenticatedSession, request},
};

#[derive(Debug, Clone)]
pub struct RefuseReason {
    pub reason: Arc<str>,
    pub details: Arc<[Arc<str>]>,
}

impl RefuseReason {
    pub fn new(reason: impl Into<Arc<str>>) -> Self {
        Self {
            reason: reason.into(),
            details: Arc::from([]),
        }
    }

    #[must_use]
    pub fn with_details<I, S>(mut self, details: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut remaining = 8 * 1024;
        let mut bounded = Vec::new();
        for detail in details.into_iter().take(20) {
            if remaining == 0 {
                break;
            }
            let detail = detail.as_ref();
            let end = detail.floor_char_boundary(remaining);
            remaining -= end;
            bounded.push(Arc::from(&detail[..end]));
        }
        self.details = bounded.into();
        self
    }
}

pub struct WorkRequestStatusMessage {
    pub request_id: Arc<str>,
    pub message: Arc<str>,
}

pub struct WorkRequestFailure {
    pub request_id: Arc<str>,
    pub reason: Arc<str>,
}

pub struct RpcClient {
    client: AuthenticatedClient,
}

impl RpcClient {
    pub async fn connect(
        peering: &PeeringEndpoint,
        api_key: Arc<str>,
        central_addr: IrohEndpointAddr,
        capabilities: request::Capabilities,
    ) -> Result<Self, AuthenticateError> {
        let client = match AuthenticatedClient::connect(
            peering,
            central_addr,
            request::Auth {
                api_key,
                capabilities,
                version: crate::build_info::VERSION.to_string(),
            },
        )
        .await
        {
            Ok(AuthenticatedSession { client, info }) => {
                tracing::info!(?info, "irpc session established");
                client
            }
            Err(AuthenticateError::Unauthorized) => {
                tracing::error!(
                    "irpc authentication rejected; the API key is likely revoked or expired. \
                     Terminating."
                );
                std::process::exit(1);
            }
            Err(e @ (AuthenticateError::Transport(_) | AuthenticateError::Connect(_))) => {
                return Err(e);
            }
        };

        Ok(Self { client })
    }

    pub async fn work_item(&self) -> Result<GetWorkItemResult, irpc::Error> {
        self.client.rpc(request::GetWorkItem).await
    }

    pub async fn refuse_work_item(
        &self,
        request_id: Arc<str>,
        reason: RefuseReason,
    ) -> Result<FreeResult, irpc::Error> {
        self.client
            .rpc(request::RefuseWorkItemWithReason {
                request_id,
                reason: reason.reason,
                details: reason.details,
            })
            .await
    }

    pub async fn heartbeat(&self) -> Result<(), irpc::Error> {
        self.client.rpc(request::Heartbeat).await
    }

    pub async fn log_settings(&self) -> Result<request::LogSettingsResult, irpc::Error> {
        self.client.rpc(request::GetLogSettings).await
    }

    pub async fn secrets(&self) -> Result<request::SecretsResult, irpc::Error> {
        self.client.rpc(request::GetSecrets).await
    }

    pub async fn work_request_free(&self, request_id: Arc<str>) -> Result<FreeResult, irpc::Error> {
        self.client
            .rpc(request::WorkRequestFree { request_id })
            .await
    }

    pub async fn work_request_update_status_message(
        &self,
        update: WorkRequestStatusMessage,
    ) -> Result<UpdateStatusMessageResult, irpc::Error> {
        self.client
            .rpc(request::WorkRequestUpdateStatus {
                request_id: update.request_id,
                message: update.message,
            })
            .await
    }

    pub async fn work_request_add_errors(
        &self,
        request_id: Arc<str>,
        errors: Vec<String>,
    ) -> Result<AddErrorsResult, irpc::Error> {
        self.client
            .rpc(request::WorkRequestAddErrors { request_id, errors })
            .await
    }

    pub async fn work_request_move_to_waiting_for_requester(
        &self,
        request_id: Arc<str>,
        files_data: Vec<app_peer_comms::message::v1::common::file::FileReference>,
    ) -> Result<MoveToWaitingForRequesterResult, irpc::Error> {
        self.client
            .rpc(request::WorkRequestMoveToWaiting {
                request_id,
                files_data,
            })
            .await
    }

    pub async fn work_request_watch_assignment(
        &self,
        request_id: Arc<str>,
    ) -> Result<irpc::channel::mpsc::Receiver<WorkAssignmentEvent>, irpc::Error> {
        self.client
            .server_streaming(request::WorkRequestWatchAssignment { request_id }, 4)
            .await
    }

    pub async fn work_request_fail(
        &self,
        failure: WorkRequestFailure,
    ) -> Result<FailResult, irpc::Error> {
        self.client
            .rpc(request::WorkRequestFail {
                request_id: failure.request_id,
                reason: failure.reason,
            })
            .await
    }
}

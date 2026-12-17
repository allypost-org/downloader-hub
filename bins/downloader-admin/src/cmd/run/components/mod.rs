use std::{sync::Arc, time::Duration};

use app_config::common::PeerCommsAdminConfig;
use app_database::DatabaseError;
use app_helpers::futures::retry_future::{RetriedOutcome, RetryConfig, RetryExhausted};
use app_peer_comms::{
    EndpointBuildError, IrohConnectError, PeeringEndpoint,
    rpc::{AuthenticateError, AuthenticatedClient, AuthenticatedSession, request},
    ticket::{self, FetchJoinTicketError, targeted::TicketTarget},
};
use arc_swap::ArcSwapOption;
use tokio::time::sleep;
use tracing::{debug, info, warn};

pub mod central;
pub mod http_api;
pub mod log_settings;

#[derive(Debug, thiserror::Error)]
pub enum ComponentError {
    #[error("Failed to bind admin HTTP server: {0}")]
    Bind(#[source] std::io::Error),
    #[error("Admin HTTP server failed: {0}")]
    Serve(#[source] std::io::Error),
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

pub type ComponentResult = Result<(), ComponentError>;
pub type ComponentExit = (&'static str, Result<(), RetryExhausted<ComponentError>>);

#[derive(Debug, thiserror::Error)]
enum CentralConnectError {
    #[error("Failed to fetch join ticket: {0}")]
    Ticket(#[from] RetryExhausted<FetchJoinTicketError>),
    #[error("Failed to build peering endpoint: {0:?}")]
    Peering(#[from] EndpointBuildError),
    #[error("irpc Auth failed: {0:?}")]
    Auth(#[source] app_peer_comms::irpc::Error),
    #[error(transparent)]
    Connect(#[from] IrohConnectError),
}

pub use central::CentralClient;

const RECONNECT_BACKOFF: [Duration; 6] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_mins(1),
];

const LIVENESS_PROBE_INTERVAL: Duration = Duration::from_secs(15);
const LIVENESS_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Supervised central client: dials central, authenticates as Admin, and
/// **reconnects automatically** when the connection drops. Exits permanently
/// only when there is no central config or the admin API key is rejected
/// (`AuthenticateError::Unauthorized`) - so a bad key never hammers central.
pub async fn connect_central(
    config: PeerCommsAdminConfig,
    central_slot: Arc<ArcSwapOption<CentralClient>>,
) {
    let Some(api) = config.api.clone() else {
        info!("No central API config provided; admin will run in DB-only mode");
        return;
    };

    let mut peering = None;

    let mut backoff_idx = 0;
    loop {
        let outcome = establish_once(&config, &api, &central_slot, &mut peering).await;

        let permanent = match &outcome {
            EstablishOutcome::Unauthorized => true,
            EstablishOutcome::Transient(e) => {
                warn!(?e, "central connect failed; backing off before retry");
                false
            }
            EstablishOutcome::Lost => {
                info!("central connection lost; reconnecting");
                false
            }
        };

        if permanent {
            if let Some(pe) = peering
                && let Err(e) = pe.router.shutdown().await
            {
                warn!(?e, "Failed to shutdown peering router");
            }
            return;
        }

        let delay = RECONNECT_BACKOFF[backoff_idx.min(RECONNECT_BACKOFF.len() - 1)];
        backoff_idx = backoff_idx.saturating_add(1);
        debug!(?delay, "sleeping before central reconnect attempt");
        sleep(delay).await;
    }
}

enum EstablishOutcome {
    Unauthorized,
    Transient(CentralConnectError),
    Lost,
}

async fn establish_once(
    config: &PeerCommsAdminConfig,
    api: &app_config::common::PeerCommsAdminApiConfig,
    central_slot: &Arc<ArcSwapOption<CentralClient>>,
    peering: &mut Option<Arc<PeeringEndpoint>>,
) -> EstablishOutcome {
    let ticket = match fetch_ticket(api).await {
        Ok(t) => t,
        Err(e) => return EstablishOutcome::Transient(e.into()),
    };

    debug!(?ticket, "Got admin join ticket");

    let central_addr = ticket.main.clone();

    let pe = match ensure_peering(config, ticket, peering).await {
        Ok(pe) => pe,
        Err(e) => return EstablishOutcome::Transient(e.into()),
    };

    let AuthenticatedSession { client, info } = match AuthenticatedClient::connect(
        &pe,
        central_addr,
        request::Auth {
            api_key: api.key.clone(),
            capabilities: request::Capabilities::Admin,
            version: crate::build_info::VERSION.to_string(),
        },
    )
    .await
    {
        Ok(authenticated) => authenticated,
        Err(AuthenticateError::Unauthorized) => {
            warn!("Central rejected the admin API key (unauthorized); not retrying");
            return EstablishOutcome::Unauthorized;
        }
        Err(AuthenticateError::Transport(e)) => {
            return EstablishOutcome::Transient(CentralConnectError::Auth(e));
        }
        Err(AuthenticateError::Connect(e)) => {
            return EstablishOutcome::Transient(e.into());
        }
    };

    info!(?info, "irpc admin session established");
    let central = Arc::new(CentralClient::new(client, api.clone()));
    central_slot.store(Some(central.clone()));

    watch_until_lost(&central).await;

    central_slot.store(None);
    EstablishOutcome::Lost
}

async fn ensure_peering(
    config: &PeerCommsAdminConfig,
    ticket: app_peer_comms::ticket::Ticket,
    peering: &mut Option<Arc<PeeringEndpoint>>,
) -> Result<Arc<PeeringEndpoint>, EndpointBuildError> {
    if let Some(pe) = peering.as_ref() {
        return Ok(Arc::clone(pe));
    }

    let pe = PeeringEndpoint::builder(config.common.clone(), ticket.topic_id())
        .with_main_node(Some(ticket.main.id))
        .with_peers(
            ticket
                .peers()
                .iter()
                .cloned()
                .chain([ticket.main])
                .collect(),
        )
        .with_refresh_url(ticket.refresh_url)
        .build()
        .await?;

    let pe = Arc::new(pe);
    *peering = Some(Arc::clone(&pe));

    Ok(pe)
}

async fn fetch_ticket(
    api: &app_config::common::PeerCommsAdminApiConfig,
) -> Result<app_peer_comms::ticket::Ticket, RetryExhausted<FetchJoinTicketError>> {
    let retry_cfg = RetryConfig::default().with_max_total_attempts(Some(5));
    let RetriedOutcome { result: res, .. } = app_helpers::futures::retry_future::run_retried(
        "Fetch admin join ticket",
        Box::new({
            let url = api.url.clone();
            let key = api.key.clone();
            move || {
                let url = url.clone();
                let key = key.clone();
                Box::pin(
                    async move { ticket::fetch_join_ticket(&url, &key, TicketTarget::Admin).await },
                )
            }
        }),
        retry_cfg,
    )
    .await;
    res
}

/// Periodically probe central until the connection looks dead (probe fails or
/// times out N times in a row), then return so the outer loop reconnects.
async fn watch_until_lost(central: &Arc<CentralClient>) {
    const FAILURE_THRESHOLD: u32 = 3;
    let mut consecutive_failures = 0_u32;
    loop {
        sleep(LIVENESS_PROBE_INTERVAL).await;
        let probe = tokio::time::timeout(LIVENESS_PROBE_TIMEOUT, central.capabilities()).await;
        match probe {
            Ok(Ok(_)) => {
                if consecutive_failures > 0 {
                    debug!("central liveness probe recovered");
                }
                consecutive_failures = 0;
            }
            Ok(Err(e)) => {
                consecutive_failures = consecutive_failures.saturating_add(1);
                warn!(?e, consecutive_failures, "central liveness probe failed");
            }
            Err(_) => {
                consecutive_failures = consecutive_failures.saturating_add(1);
                warn!(consecutive_failures, "central liveness probe timed out");
            }
        }
        if consecutive_failures >= FAILURE_THRESHOLD {
            warn!(
                consecutive_failures,
                "central liveness failure threshold reached; dropping client"
            );
            return;
        }
    }
}

use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use app_config::common::{DEFAULT_TOPIC_ID, PeerCommsCentralConfig};
use app_database::DatabaseError;
use app_helpers::futures::retry_future::{
    RetriedOutcome, RetryConfig, RetryExhausted, keep_running,
};
use app_peer_comms::{EndpointBuildError, GossipApiError, PeeringEndpoint, TopicId, rpc::RPC_ALPN};
use axum_client_ip::ParseClientIpSourceError;
use futures::FutureExt;
use tokio::task::JoinSet;
use tracing::debug;

use super::config::CentralConfig;
use crate::cmd::central::components::{rpc::CentralRpcServer, state::SharedCentralState};

pub mod database;
pub mod metrics;
pub mod peers;
pub mod rpc;
pub mod state;
pub mod worker_api;

/// The record a spawned component task resolves to: its name and its result.
pub struct ComponentExit {
    pub name: &'static str,
    pub result: Result<(), RetryExhausted<ComponentError>>,
}

pub async fn spawn(
    config: CentralConfig,
    state: SharedCentralState,
) -> Result<JoinSet<ComponentExit>, EndpointBuildError> {
    let mut js = JoinSet::new();

    let spawned = state::WorkDistributor::spawn(state.db().clone(), state.parked_workers.clone());
    state.set_distributor(spawned.distributor, spawned.join);
    state
        .restrictions
        .store(Some(Arc::new(state::Restrictions::new())));

    init_peering(config.peer, state.clone()).await?;

    js.spawn(
        keep_running(
            "WorkDistributor",
            {
                let state = state.clone();
                Box::new(move || supervise_distributor(state.clone()))
            },
            RetryConfig::default()
                .with_retry_delays(database::RETRY_DELAYS.clone())
                .with_reset_retries_after(Some(FIVE_MINS)),
        )
        .map(|RetriedOutcome { name, result }| ComponentExit { name, result }),
    );

    js.spawn(
        keep_running(
            "Database",
            {
                let state = state.clone();
                Box::new(move || database::run(state.clone()))
            },
            RetryConfig::default()
                .with_retry_delays(RETRY_DELAYS.clone())
                .with_reset_retries_after(Some(FIVE_MINS)),
        )
        .map(|RetriedOutcome { name, result }| ComponentExit { name, result }),
    );

    js.spawn(
        keep_running(
            "Peers",
            {
                let state = state.clone();
                Box::new(move || peers::run(state.clone()))
            },
            RetryConfig::default()
                .with_retry_delays(RETRY_DELAYS.clone())
                .with_reset_retries_after(Some(FIVE_MINS)),
        )
        .map(|RetriedOutcome { name, result }| ComponentExit { name, result }),
    );

    js.spawn({
        let state = state.clone();
        keep_running(
            "Worker API",
            Box::new(move || worker_api::run(config.worker_api.clone(), state.clone())),
            RetryConfig::default()
                .with_retry_delays(RETRY_DELAYS.clone())
                .with_reset_retries_after(Some(FIVE_MINS)),
        )
        .map(|RetriedOutcome { name, result }| ComponentExit { name, result })
    });

    Ok(js)
}

async fn supervise_distributor(state: SharedCentralState) -> ComponentResult {
    let handle = state
        .take_initial_distributor_handle()
        .unwrap_or_else(|| state.respawn_distributor());
    let result = handle.await;
    state.parked_workers.send_if_modified(|workers| {
        let changed = !workers.is_empty();
        workers.clear();
        changed
    });
    metrics::set_parked_workers(0);
    result.map_err(ComponentError::Distributor)
}

static RETRY_DELAYS: LazyLock<Arc<[Duration]>> = LazyLock::new(|| {
    [
        Duration::from_millis(50),
        Duration::from_millis(200),
        Duration::from_millis(500),
        Duration::from_millis(800),
        Duration::from_secs(2),
        Duration::from_secs(5),
        Duration::from_secs(10),
        Duration::from_secs(15),
        Duration::from_secs(30),
        Duration::from_mins(1),
        Duration::from_secs(30),
        Duration::from_mins(1),
    ]
    .into()
});

static FIVE_MINS: Duration = Duration::from_mins(5);

async fn init_peering(
    config: PeerCommsCentralConfig,
    state: SharedCentralState,
) -> Result<(), EndpointBuildError> {
    let topic_id = config.topic_id.map_or_else(
        || {
            let id = TopicId::from_bytes(DEFAULT_TOPIC_ID);
            debug!(?id, "Initialized topic id from default id");
            id
        },
        |x| {
            let id = TopicId::from_bytes(x);
            debug!(?id, "Initialized topic id from config");
            id
        },
    );

    let hook_state = state.clone();
    let pe = PeeringEndpoint::builder(config.common, topic_id)
        .with_router_hook(move |b| b.accept(RPC_ALPN, CentralRpcServer::new(hook_state)))
        .build()
        .await?;

    let pe = Arc::new(pe);
    let _ = state.peering.set(pe);
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum ComponentError {
    #[error(transparent)]
    Database(#[from] DatabaseError),
    #[error("WorkDistributor task ended: {0}")]
    Distributor(#[source] tokio::task::JoinError),
    #[error("Failed to subscribe to gossip topic: {0}")]
    Gossip(#[from] GossipApiError),
    #[error("Invalid request IP source: {0}")]
    RequestIpSource(#[from] ParseClientIpSourceError),
    #[error("Failed to bind to worker API: {0}")]
    Bind(#[source] std::io::Error),
    #[error("Worker API server failed: {0}")]
    Serve(#[source] std::io::Error),
}

pub type ComponentResult = Result<(), ComponentError>;

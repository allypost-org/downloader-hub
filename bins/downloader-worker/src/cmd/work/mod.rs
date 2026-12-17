use std::{sync::Arc, time::Duration};

use app_config::common::{
    PeerCommsWorkerConfig, PeerCommsWorkerTicketConfig, PeerCommsWorkerTicketFromApiConfig,
};
use app_helpers::futures::{
    retry_future::{RetriedOutcome, RetryConfig, RetryExhausted, keep_running, run_retried},
    run_future,
    task_controller::TaskController,
};
use app_peer_comms::{
    EndpointBuildError, PeeringEndpoint,
    ticket::{
        FetchJoinTicketError, Ticket,
        targeted::{TargetedTicket, TargetedTicketError, TicketTarget},
    },
};
use app_tasks::TaskRunner;
use config::WorkerConfig;
use tracing::{debug, error, trace};

pub mod config;
pub mod rpc;

mod app;

#[derive(Debug, thiserror::Error)]
pub enum WorkError {
    #[error("No API config")]
    NoApiConfig,
    #[error("Failed to get ticket: {0}")]
    Ticket(#[from] RetryExhausted<TicketError>),
    #[error(transparent)]
    Peering(#[from] EndpointBuildError),
    #[error(transparent)]
    Worker(#[from] RetryExhausted<WorkerRunError>),
}

#[derive(Debug, thiserror::Error)]
pub enum TicketError {
    #[error("Invalid ticket: {0}")]
    Parse(#[from] TargetedTicketError),
    #[error("Failed to fetch join ticket: {0}")]
    Fetch(#[from] FetchJoinTicketError),
}

#[derive(Debug, thiserror::Error)]
pub enum WorkerRunError {
    #[error(transparent)]
    Ticket(#[from] TicketError),
    #[error(transparent)]
    Run(#[from] app::RunError),
}

pub fn run(config: WorkerConfig) -> Result<(), WorkError> {
    debug!(config = ?config, "Running worker");

    let Some(x) = run_future(async_run(config)) else {
        debug!("Exited on signal");
        return Ok(());
    };

    x
}

async fn async_run(config: WorkerConfig) -> Result<(), WorkError> {
    let task_config = config.task;

    let conf = config
        .peer
        .ticket
        .api
        .clone()
        .ok_or(WorkError::NoApiConfig)?;

    let actions = Arc::new(app_actions::Actions::new(
        Arc::new(app_actions::ActionCtx::new(
            config.endpoint,
            config.dependency_paths,
            config.request,
            config.trash,
        )),
        config.disabled_entries.entries,
    ));

    let peering = init_peering_endpoint(config.peer).await?;

    let worker_loop = app::WorkerLoop::new();

    let mut tc = TaskController::new();

    tc.spawn(TaskRunner::run(task_config));
    tc.spawn(delete_expired_tags_loop(peering.clone()));
    tc.spawn(refresh_settings_loop(worker_loop.clone()));

    let RetriedOutcome { result: res, .. } = keep_running(
        "Worker",
        Box::new({
            let conf = conf.clone();
            let actions = actions.clone();
            let peering = peering.clone();
            let loop_state = worker_loop.clone();
            move || {
                run_worker(
                    conf.clone(),
                    actions.clone(),
                    peering.clone(),
                    loop_state.clone(),
                )
            }
        }),
        RetryConfig::default()
            .with_retry_delays(Arc::from([
                Duration::from_millis(300),
                Duration::from_millis(500),
                Duration::from_millis(700),
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_millis(3500),
                Duration::from_secs(5),
                Duration::from_secs(8),
                Duration::from_secs(5),
                Duration::from_secs(8),
                Duration::from_secs(5),
            ]))
            .with_reset_retries_after(Some(Duration::from_mins(5))),
    )
    .await;

    tc.cancel();

    Ok(res?)
}

async fn run_worker(
    conf: PeerCommsWorkerTicketFromApiConfig,
    actions: Arc<app_actions::Actions>,
    peering: Arc<PeeringEndpoint>,
    loop_state: app::WorkerLoop,
) -> Result<(), WorkerRunError> {
    let central_addr = match fetch_ticket_from_api(&conf).await {
        Ok(t) => t.main,
        Err(e) => {
            error!(?e, "Failed to re-fetch join-ticket for worker");
            return Err(e.into());
        }
    };
    Ok(app::run(actions, peering, loop_state, conf, central_addr).await?)
}

async fn delete_expired_tags_loop(peering: Arc<PeeringEndpoint>) {
    loop {
        match peering.delete_expired_tags().await {
            Ok(x) => {
                if x > 0 {
                    debug!(count = x, "Deleted expired tags");
                }
            }
            Err(e) => error!(?e, "Failed to delete expired tags"),
        }

        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

async fn refresh_settings_loop(loop_state: app::WorkerLoop) {
    loop {
        let jitter = rand::random_range(0..5_000u64);
        tokio::time::sleep(Duration::from_millis(30_000 + jitter)).await;
        app::refresh_dynamic_settings(&loop_state).await;
    }
}

async fn init_peering_endpoint(
    config: PeerCommsWorkerConfig,
) -> Result<Arc<PeeringEndpoint>, WorkError> {
    let ticket = run_retried(
        "Get ticket",
        Box::new({
            let ticket = config.ticket.clone();
            move || get_ticket(ticket.clone())
        }),
        RetryConfig::default()
            .with_retry_delays(Arc::from([
                Duration::from_millis(300),
                Duration::from_millis(500),
                Duration::from_millis(700),
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_millis(3500),
                Duration::from_secs(5),
                Duration::from_secs(8),
                Duration::from_secs(5),
                Duration::from_secs(8),
                Duration::from_secs(5),
            ]))
            .with_reset_retries_after(Some(Duration::from_mins(3))),
    )
    .await
    .result?;

    debug!(target: PeeringEndpoint::trace_span_name(), ?ticket, "Got ticket");

    let pe = PeeringEndpoint::builder(config.common, ticket.topic_id())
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

    Ok(pe)
}

async fn get_ticket(config: PeerCommsWorkerTicketConfig) -> Result<Ticket, TicketError> {
    if let Some(ticket_config) = config.ticket {
        trace!(target: PeeringEndpoint::trace_span_name(), ?ticket_config, "Parsing ticket from config");
        let ticket = TargetedTicket::from_str(&ticket_config.ticket, TicketTarget::Worker)
            .map(Ticket::from)?;
        return Ok(ticket);
    }

    let api_config = config
        .api
        .as_ref()
        .expect("At least one of `api_url` or `ticket` must be set");

    fetch_ticket_from_api(api_config).await
}

async fn fetch_ticket_from_api(
    api: &PeerCommsWorkerTicketFromApiConfig,
) -> Result<Ticket, TicketError> {
    Ok(app_peer_comms::ticket::fetch_join_ticket(&api.url, &api.key, TicketTarget::Worker).await?)
}

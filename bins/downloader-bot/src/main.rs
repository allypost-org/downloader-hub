use app_config::BootConfig;
use app_helpers::futures::run_future;
use tracing::{Level, debug, trace};

#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

mod build_info;
mod cmd;
mod config;
mod peering;

fn main() {
    app_requests::install_default_crypto_provider()
        .expect("install rustls aws-lc-rs CryptoProvider");

    let loaded_dotenv = dotenvy::dotenv();

    if let Err(e) = dotenvy::dotenv()
        && !e.not_found()
    {
        panic!("Failed to load dotenv file: {e:?}");
    }

    let config = config::Config::init_parsed().expect("Failed to initialize config");

    let file_log_level = config.log_file_level.as_deref().map(|s| {
        s.parse::<Level>()
            .unwrap_or_else(|e| panic!("Invalid --log-file-level {s:?}: {e}"))
    });

    app_logger::init_with_options(
        app_logger::LogOptions::default()
            .with_log_file(config.log_file.clone())
            .with_console_format(config.log_format)
            .with_file_format(config.log_file_format)
            .with_file_log_level(file_log_level),
    );

    match loaded_dotenv {
        Err(_) => {
            debug!("No dotenv file found");
        }
        Ok(loaded_dotenv) => {
            debug!(path = ?loaded_dotenv, "Loaded dotenv file");
        }
    }

    trace!(config = ?config, "Running with config");
    debug!(
        app_name = build_info::NAME_WITH_VERSION,
        app_version = build_info::VERSION,
        built = app_config::BUILD_DATE,
        rustc_version = app_config::BUILD_RUSTC_VERSION,
        "Build info"
    );

    run_future(async_main(config));
}

async fn async_main(config: config::Config) -> Result<(), peering::InitPeeringError> {
    let capabilities = app_peer_comms::rpc::request::Capabilities::Bot(
        app_peer_comms::rpc::request::BotCapabilities {
            platform: config.cmd.platform().to_string(),
        },
    );
    let rpc = peering::init_peering_endpoint(config.peer, capabilities).await?;
    let dependency_paths = std::sync::Arc::new(config.dependency_paths.clone());

    cmd::run(config.cmd, rpc, dependency_paths).await;

    Ok(())
}

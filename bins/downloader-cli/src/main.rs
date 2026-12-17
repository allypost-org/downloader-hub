use std::{collections::HashSet, fmt::Debug, io::stderr, path::PathBuf, result::Result, sync::Arc};

use app_actions::{
    Actions,
    actions::{
        Action, ActionRequest,
        handlers::{file_rename_to_id::RenameToId, split_scenes::SplitScenes},
    },
    extractors::ExtractInfoRequest,
};
use app_config::BootConfig;
use futures::{StreamExt, stream::FuturesUnordered};
use http::{HeaderValue, header};
use tracing::{debug, error, info, warn};
use tracing_subscriber::{filter::LevelFilter, util::SubscriberInitExt};

use crate::config::{Config, RunConfig};

#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

mod config;

#[tokio::main]
#[expect(clippy::too_many_lines)]
async fn main() {
    init_log();

    let config = Config::init_parsed().expect("Failed to init config");

    let actions = Actions::new(
        Arc::new(app_actions::ActionCtx::new(
            config.endpoint.clone(),
            config.dependency_paths.clone(),
            config.request.clone(),
            config.trash.clone(),
        )),
        config.disabled_entries.entries.clone(),
    );

    debug!(config = ?config, "Running with config");

    let urls = get_explicit_urls(&config.run);
    let mut urls = print_errors("urls", urls);

    let files = get_explicit_files(&config.run);
    let mut files = print_errors("files", files);

    let cli_config = &config.run;

    for x in &cli_config.entries_group.urls_or_files {
        let mut errs = vec![];

        match parse_url(x) {
            Ok(url) => {
                urls.push(url);
                continue;
            }
            Err(e) => errs.push(e.to_string()),
        }

        match parse_file(x) {
            Ok(file) => {
                files.push(file);
                continue;
            }
            Err(e) => errs.push(e.to_string()),
        }

        warn!("Failed to parse {x:?} as URL or file: {errs:?}");
    }

    debug!(urls = ?urls, files = ?files, "Parsed urls and files");

    info!("Outputting to {:?}", cli_config.output_directory);

    info!("Starting download");
    let cookie = cli_config.cookie.clone();
    let downloaded_urls = urls
        .into_iter()
        .map(|url| {
            let cookie = cookie.clone();
            let actions = actions.clone();
            async move {
                let url_str = url.to_string();
                let mut request = ExtractInfoRequest::new(url);
                if let Some(cookie) = cookie.as_deref() {
                    match HeaderValue::from_str(cookie) {
                        Ok(value) => request = request.with_header(header::COOKIE, value),
                        Err(e) => warn!("Ignoring invalid --cookie value: {e}"),
                    }
                }
                actions
                    .download_file(request, &cli_config.output_directory)
                    .await
                    .into_iter()
                    .map(|x| x.map_err(|e| (url_str.clone(), e)))
                    .collect::<Vec<_>>()
            }
        })
        .collect::<FuturesUnordered<_>>()
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    debug!(urls = ?downloaded_urls, "Downloaded urls");

    let split = split_vec_err(downloaded_urls);
    let downloaded = split.ok;
    let failed_downloaded = split.err;
    info!(
        "Download completed: downloaded {} files, failed to download {} files",
        downloaded.len(),
        failed_downloaded.len()
    );

    let to_fix = downloaded
        .into_iter()
        .map(|x| x.path)
        .chain(files.clone())
        .collect::<Vec<_>>();

    debug!(files = ?to_fix, "Files to fix");
    info!("Starting fixing of {} files", to_fix.len());
    let fixed_files = to_fix
        .into_iter()
        .map(|x| {
            let actions = actions.clone();
            async move {
                actions
                    .fix_file(x.as_path())
                    .await
                    .map(|n| (x.clone(), n))
                    .map_err(|e| (x, e))
            }
        })
        .collect::<FuturesUnordered<_>>()
        .collect::<Vec<_>>()
        .await;

    let split = split_vec_err(fixed_files);
    let fixed = split.ok;
    let failed_fixed = split.err;
    info!(
        "Fixing completed: fixed {} files, failed to fix {} files",
        fixed.len(),
        failed_fixed.len()
    );

    if cli_config.and_rename {
        let files_set = {
            let mut new = HashSet::new();
            new.extend(files);
            new
        };

        for (old, new) in &fixed {
            if files_set.contains(old) {
                let req = match ActionRequest::in_same_dir(new.file_path.clone()) {
                    Some(x) => x,
                    None => {
                        error!("Failed to get request for {new:?}");
                        continue;
                    }
                };

                if let Err(e) = RenameToId.run(actions.ctx(), &req).await {
                    error!("Failed to rename {new:?}: {e:?}");
                }
            }
        }
    }

    let split_files = get_explicit_split_files(&config.run)
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    info!("Starting split of {} files", split_files.len());
    let mut failed_split = vec![];
    for f in split_files {
        let req = ActionRequest::new(f.clone(), cli_config.output_directory.clone());

        if let Err(e) = SplitScenes.run(actions.ctx(), &req).await {
            error!("Failed to split {f:?}: {e}");
            failed_split.push((f.clone(), e));
        }
    }

    let (partially_failed_downloaded, failed_downloaded) = failed_downloaded
        .into_iter()
        .partition::<Vec<_>, _>(|(_url, x)| x.is_soft_error());

    for (x, e) in partially_failed_downloaded {
        warn!("Failed to download {x:?} (marked as soft error): {e}");
    }

    if !failed_downloaded.is_empty() || !failed_fixed.is_empty() || !failed_split.is_empty() {
        for (x, e) in failed_downloaded {
            error!("Failed to download {x:?}: {e}");
        }

        for (x, e) in failed_fixed {
            error!("Failed to fix {x:?}: {e}");
        }

        for (x, e) in failed_split {
            error!("Failed to split {x:?}: {e}");
        }

        std::process::exit(1);
    }
}

struct Split<T, E> {
    ok: Vec<T>,
    err: Vec<E>,
}

fn split_vec_err<T: Debug, E: Debug>(v: Vec<Result<T, E>>) -> Split<T, E> {
    let mut split = Split {
        ok: Vec::new(),
        err: Vec::new(),
    };

    for x in v {
        match x {
            Ok(x) => split.ok.push(x),
            Err(e) => split.err.push(e),
        }
    }

    split
}

fn print_errors<T: Sized, E: std::fmt::Display>(
    name: &str,
    maybe_errors: Vec<Result<T, E>>,
) -> Vec<T> {
    let errors = maybe_errors
        .iter()
        .filter_map(|maybe_err| maybe_err.as_ref().err())
        .collect::<Vec<_>>();

    if !errors.is_empty() {
        let err = format!("Errors parsing {}", name);
        error!(err);
        for error in errors {
            error!("{error}");
        }
        std::process::exit(1);
    }

    maybe_errors
        .into_iter()
        .filter_map(|maybe_err| maybe_err.map_or_else(|_| None, |x| Some(x)))
        .collect()
}

#[derive(Debug, thiserror::Error)]
#[error("Failed to parse {input:?} as URL: {source}")]
struct InvalidUrl {
    input: String,
    source: url::ParseError,
}

#[derive(Debug, thiserror::Error)]
#[error("Failed to parse {input:?} as path: {source}")]
struct InvalidPath {
    input: PathBuf,
    source: FileError,
}

#[derive(Debug, thiserror::Error)]
enum FileError {
    #[error("File does not exist")]
    Missing,
    #[error("Is not a file")]
    NotAFile,
}

fn get_explicit_urls(run: &RunConfig) -> Vec<Result<url::Url, InvalidUrl>> {
    run.entries_group
        .urls
        .iter()
        .map(|u| {
            parse_url(u).map_err(|source| InvalidUrl {
                input: u.clone(),
                source,
            })
        })
        .collect::<Vec<_>>()
}

fn parse_url(u: &str) -> Result<url::Url, url::ParseError> {
    url::Url::parse(u)
}

fn get_explicit_split_files(run: &RunConfig) -> Vec<Result<PathBuf, InvalidPath>> {
    parse_files(&run.entries_group.split_files)
}

fn get_explicit_files(run: &RunConfig) -> Vec<Result<PathBuf, InvalidPath>> {
    parse_files(&run.entries_group.files)
}

fn parse_files(files: &[PathBuf]) -> Vec<Result<PathBuf, InvalidPath>> {
    files
        .iter()
        .map(|f| {
            parse_file(f).map_err(|source| InvalidPath {
                input: f.clone(),
                source,
            })
        })
        .collect::<Vec<_>>()
}

fn parse_file<T: Into<PathBuf>>(f: T) -> Result<PathBuf, FileError> {
    let f = f.into();

    if !f.exists() {
        return Err(FileError::Missing);
    }

    if !f.is_file() {
        return Err(FileError::NotAFile);
    }

    Ok(f)
}

fn init_log() {
    tracing_subscriber::fmt()
        .with_ansi(true)
        .with_env_filter(
            tracing_subscriber::filter::Builder::default()
                .with_default_directive(LevelFilter::INFO.into())
                .with_env_var("DOWNLOADER_HUB_LOG_LEVEL")
                .from_env_lossy(),
        )
        .with_writer(stderr)
        .finish()
        .init();
}

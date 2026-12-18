use std::{
    io::Write,
    ops::Sub,
    path::PathBuf,
    process::{self, Stdio},
    time::{Duration, SystemTime},
};

use app_helpers::{
    fs::{file_size, temp_dir::TempDir, temp_file::TempFile},
    id::time_id,
};
use http::header;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tracing::{debug, trace};

use crate::{
    ActionCtx,
    downloaders::{
        DownloadRequest, DownloadResult, Downloader, DownloaderError, DownloaderOptions,
        DownloaderReturn, ExceededMaxFilesize, handlers::generic,
    },
    handler::HandlerMeta,
};

#[derive(Debug, Default)]
pub struct YtDlp;

const MAX_FORMAT_SELECTOR: &str =
    "bestvideo[height<=1080]+bestaudio/best[height<=1080]/bestvideo+bestaudio/best";

impl HandlerMeta for YtDlp {
    const NAME: &'static str = "YtDlp";

    fn description(&self) -> &'static str {
        "Downloads videos and images using yt-dlp. Supports a wide range of sites."
    }
}

impl Downloader for YtDlp {
    type Error = DownloaderError;

    async fn can_download(&self, _request: &DownloadRequest) -> bool {
        true
    }

    async fn download(&self, ctx: &ActionCtx, req: &DownloadRequest) -> DownloaderReturn {
        match self.download_one(ctx, req).await {
            Ok(x) => Ok(x),
            Err(e) if req.fallibility().can_fail() && !e.is_max_filesize() => {
                Err(DownloaderError::FallibleFailed(e.original_message()))
            }
            Err(e) => Err(e),
        }
    }
}

impl YtDlp {
    #[expect(clippy::too_many_lines)]
    pub async fn download_one(
        &self,
        ctx: &ActionCtx,
        request: &DownloadRequest,
    ) -> Result<DownloadResult, DownloaderError> {
        let yt_dlp = ctx.dependency_paths.yt_dlp_path();
        trace!("`yt-dlp' binary: {:?}", &yt_dlp);
        let temp_dir = TempDir::in_tmp_with_prefix("downloader-hub_yt-dlp-").map_err(|e| {
            DownloaderError::Error(format!(
                "Failed to create temporary directory for yt-dlp: {e:?}"
            ))
        })?;
        let output_template = get_output_template(temp_dir.path());
        let opts = request
            .downloader_options::<YtDlpOptions>()
            .unwrap_or_default();

        debug!(?opts, "Running with downloader options");

        let parsed_url = request.url.url();
        let host_str = parsed_url.host_str().unwrap_or_default();
        let in_a_year = SystemTime::now()
            .checked_add(Duration::from_hours(8760))
            .unwrap_or_else(SystemTime::now)
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_else(|_| Duration::from_secs(0))
            .as_secs();

        let cookie_values = request
            .url
            .headers()
            .get_all(header::COOKIE)
            .into_iter()
            .flat_map(|x| x.to_str())
            .flat_map(|x| {
                x.split("; ")
                    .map(|x| x.splitn(2, '=').collect::<Vec<&str>>())
                    .filter(|x| x.len() == 2)
                    .map(|x| (x[0].trim(), x[1].trim()))
                    .map(|(k, v)| {
                        format!(
                            "{host}\tFALSE\t/\tTRUE\t{expires}\t{k}\t{v}",
                            host = host_str,
                            expires = in_a_year,
                        )
                    })
            })
            .collect::<Vec<String>>();

        debug!("template: {:?}", &output_template);
        let mut cmd = Command::new(yt_dlp);
        cmd.kill_on_drop(true);
        let cmd = {
            let mut cmd = cmd
                .arg("--no-check-certificate")
                .args(["--socket-timeout", "120"])
                .arg("--no-part")
                .arg("--no-mtime")
                .arg("--no-embed-metadata")
                .arg("--no-config")
                .arg("--no-playlist")
                .args(["--format", MAX_FORMAT_SELECTOR]);

            if let Some(max_filesize) = opts.max_filesize {
                cmd = cmd
                    .arg("--max-filesize")
                    .arg(format!("{}K", max_filesize / 1000));
            }

            if !cookie_values.is_empty() {
                debug!("Adding cookie headers: {:?}", &cookie_values);

                let mut cookie_file =
                    TempFile::new_with_prefix("cookie-headers-").map_err(|e| {
                        DownloaderError::Error(format!(
                            "Failed to create temporary file for yt-dlp cookie headers: {e:?}"
                        ))
                    })?;

                cookie_file
                    .file_mut()
                    .write_all(
                        format!(
                            "# Netscape HTTP Cookie File\n{cookie_values}\n",
                            cookie_values = cookie_values.join("\n")
                        )
                        .as_bytes(),
                    )
                    .map_err(|e| {
                        DownloaderError::Error(format!(
                            "Failed to write cookie headers to file: {e:?}"
                        ))
                    })?;

                cmd = cmd.arg("--cookies").arg(cookie_file.path());
            }

            cmd = cmd
                .args([
                    "--trim-filenames",
                    generic::MAX_FILENAME_LENGTH.sub(5).to_string().as_str(),
                ])
                .args(
                    request
                        .url
                        .headers()
                        .iter()
                        .filter(|x| x.0 != header::COOKIE)
                        .flat_map(|(k, v)| {
                            vec![
                                "--add-header".to_string(),
                                format!("{k}:{v}", k = k, v = v.to_str().unwrap_or_default()),
                            ]
                        }),
                )
                .args([
                    "--output",
                    output_template.to_str().ok_or_else(|| {
                        DownloaderError::Error("Failed to convert path to string".to_string())
                    })?,
                ])
                .args(["--user-agent", &ctx.request.user_agent])
                .args(["--no-simulate", "--print", "after_move:filepath"])
                .arg(request.url.url().as_str());

            cmd.stdin(Stdio::null())
        };
        debug!("Running cmd: {:?}", &cmd);
        let cmd_output = cmd.output().await;
        trace!("Cmd output: {:?}", &cmd_output);
        let new_file_path = match cmd_output {
            Ok(process::Output {
                stdout,
                stderr,
                status,
            }) => {
                if status.success() {
                    let output = String::from_utf8(stdout).map_err(|e| {
                        DownloaderError::Error(format!("Failed to convert output to UTF-8: {e:?}"))
                    })?;
                    let output_path = PathBuf::from(output.trim());

                    if !output_path.exists() {
                        return Err(missing_file_err(&opts));
                    }

                    debug!("yt-dlp successful download to file: {:?}", output_path);
                    output_path
                } else if is_image_error(stderr.clone()) {
                    return generic::Generic.download(ctx, request).await;
                } else {
                    return Err(DownloaderError::Error(format!(
                        "yt-dlp failed downloading item: status {status:?} stdout {stdout:?} \
                         stderr {stderr:?}",
                        status = status,
                        stdout = String::from_utf8_lossy(&stdout),
                        stderr = String::from_utf8_lossy(&stderr),
                    )));
                }
            }
            Err(_) => {
                return Err(DownloaderError::Error(format!(
                    "yt-dlp failed downloading item: {cmd_output:?}"
                )));
            }
        };

        if !new_file_path.exists() {
            return Err(missing_file_err(&opts));
        }

        let final_file_path = request
            .download_dir()
            .join(new_file_path.file_name().unwrap_or_default());

        tokio::fs::copy(&new_file_path, &final_file_path)
            .await
            .map_err(|e| {
                DownloaderError::Error(format!(
                    "Failed to copy file from {new_file_path:?} to {final_file_path:?}: {e:?}"
                ))
            })?;

        Ok(DownloadResult {
            request: request.clone(),
            path: final_file_path,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(Default)]
pub struct YtDlpOptions {
    #[serde(with = "file_size::serde_maybe", default)]
    max_filesize: Option<u64>,
}

impl YtDlpOptions {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn with_max_filesize(mut self, max_filesize: Option<u64>) -> Self {
        self.max_filesize = max_filesize;
        self
    }
}

impl From<YtDlpOptions> for DownloaderOptions {
    fn from(val: YtDlpOptions) -> Self {
        serde_json::to_value(val).map_or_default(|x| {
            x.as_object()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect()
        })
    }
}

fn get_output_template<S: Into<PathBuf>>(download_dir: S) -> PathBuf {
    let file_identifier = time_id();
    let file_name = format!("{file_identifier}.%(id).64s.%(ext)s");

    download_dir.into().join(file_name)
}

fn missing_file_err(opts: &YtDlpOptions) -> DownloaderError {
    opts.max_filesize.map_or_else(
        || DownloaderError::Error("yt-dlp finished but file does not exist.".to_string()),
        |limit| {
            DownloaderError::ExceedsMaxFilesize(ExceededMaxFilesize {
                limit: size::Size::from_bytes(limit),
            })
        },
    )
}

fn is_image_error(output: Vec<u8>) -> bool {
    let output = String::from_utf8(output).unwrap_or_default();
    let output = output.trim();

    trace!("yt-dlp output: {output}");

    output.ends_with(". Maybe an image?")
}

use std::{
    future::Future,
    path::{Path, PathBuf},
};

use futures::{StreamExt, stream::FuturesUnordered};
use serenity::all::CreateAttachment;
use size::Size;
use tokio::sync::Mutex;
use tracing::trace;

const DISCORD_MAX_ATTACHMENTS_PER_MESSAGE: usize = 10;

#[derive(Debug, Clone)]
pub struct AttachmentFailure {
    pub path: PathBuf,
    pub error: String,
}

fn attachment_filename(path: &Path, suggested_name: Option<&Path>) -> Option<String> {
    suggested_name
        .and_then(Path::file_name)
        .or_else(|| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
}

#[tracing::instrument(skip_all)]
pub async fn send_attachment_groups<TFiles, TFile, TName, F, Fut, E>(
    files: TFiles,
    max_size: Size,
    mut on_group: F,
) -> Vec<AttachmentFailure>
where
    TFiles: IntoIterator<Item = (TFile, Option<TName>)> + Send + std::fmt::Debug,
    TFile: AsRef<Path> + Send,
    TName: AsRef<Path> + Send,
    F: FnMut(Vec<CreateAttachment>) -> Fut + Send,
    Fut: Future<Output = Result<(), E>> + Send,
    E: std::fmt::Display,
{
    trace!(?files, ?max_size, "Getting file infos");
    let FileInfos {
        infos: file_infos,
        mut failed,
    } = infos_from_files(files).await;
    trace!(?file_infos, "Got file infos");

    let mut current_group = Vec::<CreateAttachment>::new();
    let mut current_group_paths = Vec::<PathBuf>::new();
    let mut current_group_size = Size::from_const(0);

    for info in file_infos {
        let path = info.path.clone();
        let size = Size::from_const(info.metadata.len().cast_signed());

        if size > max_size {
            trace!(?path, ?size, ?max_size, "File is too large");
            failed.push(AttachmentFailure {
                path,
                error: format!("file is too large: {} > {}", size, max_size),
            });
            continue;
        }

        let Some(filename) = attachment_filename(&info.path, info.suggested_name.as_deref()) else {
            failed.push(AttachmentFailure {
                path: info.path.clone(),
                error: "attachment has no filename".to_string(),
            });
            continue;
        };

        let attachment = match tokio::fs::File::open(&info.path).await {
            Ok(file) => match CreateAttachment::file(&file, filename).await {
                Ok(a) => a,
                Err(e) => {
                    failed.push(AttachmentFailure {
                        path: info.path.clone(),
                        error: format!("failed to read attachment: {e}"),
                    });
                    continue;
                }
            },
            Err(e) => {
                failed.push(AttachmentFailure {
                    path: info.path.clone(),
                    error: format!("failed to open attachment: {e}"),
                });
                continue;
            }
        };

        if !current_group.is_empty()
            && (current_group.len() >= DISCORD_MAX_ATTACHMENTS_PER_MESSAGE
                || current_group_size + size > max_size)
        {
            trace!(
                group_len = current_group.len(),
                ?current_group_size,
                "Flushing group"
            );
            current_group_size = Size::from_const(0);
            let group_paths = std::mem::take(&mut current_group_paths);
            if let Err(e) = on_group(std::mem::take(&mut current_group)).await {
                let e = e.to_string();
                for p in group_paths {
                    failed.push(AttachmentFailure {
                        path: p,
                        error: e.clone(),
                    });
                }
            }
        }

        current_group_paths.push(path);
        current_group.push(attachment);
        current_group_size += size;
    }

    if !current_group.is_empty() {
        trace!(group_len = current_group.len(), "Flushing final group");
        if let Err(e) = on_group(current_group).await {
            let e = e.to_string();
            for p in current_group_paths {
                failed.push(AttachmentFailure {
                    path: p,
                    error: e.clone(),
                });
            }
        }
    }

    trace!(?failed, "Got final failures");

    failed
}

#[derive(Debug)]
struct FileInfo {
    path: PathBuf,
    suggested_name: Option<PathBuf>,
    metadata: std::fs::Metadata,
}

struct FileInfos {
    infos: Vec<FileInfo>,
    failed: Vec<AttachmentFailure>,
}

async fn infos_from_files<TFiles, TFile, TName>(files: TFiles) -> FileInfos
where
    TFiles: IntoIterator<Item = (TFile, Option<TName>)>,
    TFile: AsRef<Path> + Send,
    TName: AsRef<Path> + Send,
{
    let failed = std::sync::Arc::new(Mutex::new(Vec::new()));

    let infos = files
        .into_iter()
        .map(|(file, suggested_name)| {
            let file_path = file.as_ref().to_path_buf();
            let suggested_name = suggested_name.map(|name| name.as_ref().to_path_buf());
            let failed = failed.clone();

            async move {
                let metadata = match tokio::fs::metadata(&file_path).await {
                    Ok(meta) => meta,
                    Err(e) => {
                        trace!(?e, "Failed to get metadata for file");
                        failed.lock().await.push(AttachmentFailure {
                            path: file_path.clone(),
                            error: "failed to get metadata for file".to_string(),
                        });
                        return None;
                    }
                };

                Some(FileInfo {
                    path: file_path,
                    suggested_name,
                    metadata,
                })
            }
        })
        .collect::<FuturesUnordered<_>>()
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();

    let failed = failed.lock().await.iter().cloned().collect();

    FileInfos { infos, failed }
}

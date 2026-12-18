use std::{
    collections::HashMap,
    fs::Metadata,
    path::{Path, PathBuf},
    sync::Arc,
};

use app_helpers::fs::file_type::{infer_file_type, mime};
use futures::{StreamExt, stream::FuturesUnordered};
use size::Size;
use teloxide::types::{
    InputFile, InputMedia, InputMediaAudio, InputMediaDocument, InputMediaPhoto, InputMediaVideo,
};
use tokio::sync::Mutex;
use tracing::trace;

const MAX_PHOTO_SIZE: Size = Size::from_const(10 * size::MEGABYTE);

#[derive(Debug)]
pub struct MediaGroup {
    pub media: Vec<InputMedia>,
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct FileGroupFailure {
    pub path: PathBuf,
    pub error: String,
}

#[derive(Debug)]
pub struct MediaGroups {
    pub groups: Vec<MediaGroup>,
    /// Sent one per message so each can carry its own "Send as media" button,
    /// which albums cannot have.
    pub png_documents: Vec<PathBuf>,
    pub failed: Vec<FileGroupFailure>,
}

#[tracing::instrument(skip_all)]
pub async fn files_to_input_media_groups<TFiles, TFile>(
    dependency_paths: Arc<app_config::common::ProgramPathConfig>,
    files: TFiles,
    max_size: Size,
) -> MediaGroups
where
    TFiles: IntoIterator<Item = TFile> + Send + std::fmt::Debug,
    TFile: AsRef<Path>,
{
    trace!(?files, "Getting file infos");
    let FileInfos {
        infos: file_info,
        mut failed,
    } = infos_from_files(dependency_paths, files).await;
    trace!(?file_info, "Got file infos");

    trace!("Converting to media files");
    let media_files = file_info.into_iter().map(|file_info| {
        let input_file = InputFile::file(file_info.path.clone());

        // Send GIFs and PNGs as documents: Telegram plays GIF documents as
        // animations, and converts PNG photos to JPGs.
        // Optional todo: Also handle silent videos as animations
        if file_info
            .mime
            .as_ref()
            .is_some_and(|x| matches!(x.essence_str(), "image/gif" | "image/png"))
        {
            trace!(?file_info, "Handling GIF or PNG as document");
            return FileInfoWithMedia {
                file_info,
                media: InputMedia::Document(InputMediaDocument::new(input_file)),
            };
        }

        let file_type = file_info
            .mime
            .as_ref()
            .map(|f| f.type_().as_str().to_lowercase());
        let media = match file_type.as_deref() {
            Some("audio") => InputMedia::Audio(InputMediaAudio::new(input_file)),
            Some("video") => InputMedia::Video(InputMediaVideo::new(input_file)),
            Some("image") if file_info.dimensions_within_limits() => {
                InputMedia::Photo(InputMediaPhoto::new(input_file))
            }
            _ => InputMedia::Document(InputMediaDocument::new(input_file)),
        };

        FileInfoWithMedia { file_info, media }
    });
    trace!(?media_files, "Converted to media files");

    let (chunkable_groups, pngs) = {
        #[derive(Debug, Eq, PartialEq, Hash)]
        enum ChunkGroup {
            Png,
            Document,
            Audio,
            Other,
        }

        let mut groups = HashMap::<ChunkGroup, Vec<FileInfoWithMedia>>::new();
        for f in media_files {
            let group_name = match f.media {
                InputMedia::Audio(_) => ChunkGroup::Audio,
                InputMedia::Document(_) if f.file_info.is_png() => ChunkGroup::Png,
                InputMedia::Document(_) => ChunkGroup::Document,
                InputMedia::Photo(_) | InputMedia::Video(_) | InputMedia::Animation(_) => {
                    ChunkGroup::Other
                }
            };

            if let Some(group) = groups.get_mut(&group_name) {
                group.push(f);
            } else {
                groups.insert(group_name, vec![f]);
            }
        }

        let pngs = groups.remove(&ChunkGroup::Png).unwrap_or_default();

        (groups.into_values().collect::<Vec<_>>(), pngs)
    };
    trace!(?chunkable_groups, "Partitioned files");

    let mut groups = Vec::new();
    for group in chunkable_groups {
        let Chunked {
            groups: chunks,
            failed: failed_inner,
        } = chunk(group, max_size);
        failed.extend(failed_inner);
        groups.extend(chunks.into_iter().map(|chunk| {
            let paths = chunk
                .iter()
                .map(|item| item.file_info.path.clone())
                .collect();
            let media = chunk.into_iter().map(|item| item.media).collect();
            MediaGroup { media, paths }
        }));
    }
    trace!(?groups, "Got file groupings");

    let mut png_documents = Vec::new();
    for png in pngs {
        let Chunked {
            groups: chunks,
            failed: failed_inner,
        } = chunk(vec![png], max_size);
        failed.extend(failed_inner);
        png_documents.extend(chunks.into_iter().flatten().map(|item| item.file_info.path));
    }
    trace!(?png_documents, "Got standalone PNG documents");

    trace!(?failed, "Got final failed paths");

    MediaGroups {
        groups,
        png_documents,
        failed,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PhotoIncompatibility {
    #[error("could not read the file")]
    Unreadable,
    #[error("the file is not an image")]
    NotAnImage,
    #[error("the file is too large to send as a photo: {0} > {max}", max = MAX_PHOTO_SIZE)]
    TooLarge(Size),
    #[error("the image dimensions are outside Telegram's photo limits")]
    Dimensions,
}

pub async fn check_photo_compatible(
    dependency_paths: Arc<app_config::common::ProgramPathConfig>,
    path: &Path,
) -> Result<(), PhotoIncompatibility> {
    let FileInfos { infos, .. } = infos_from_files(dependency_paths, [path]).await;
    let info = infos
        .into_iter()
        .next()
        .ok_or(PhotoIncompatibility::Unreadable)?;

    if info.mime.as_ref().is_none_or(|m| m.type_() != "image") {
        return Err(PhotoIncompatibility::NotAnImage);
    }

    let size = Size::from_const(info.metadata.len().cast_signed());
    if size > MAX_PHOTO_SIZE {
        return Err(PhotoIncompatibility::TooLarge(size));
    }

    if !info.dimensions_within_limits() {
        return Err(PhotoIncompatibility::Dimensions);
    }

    Ok(())
}

#[derive(Debug)]
struct FileInfo {
    path: PathBuf,
    metadata: Metadata,
    mime: Option<mime::Mime>,
    dimensions: Option<FileDimensions>,
}

impl FileInfo {
    fn is_png(&self) -> bool {
        self.mime
            .as_ref()
            .is_some_and(|m| m.essence_str() == "image/png")
    }

    pub const fn dimensions_within_limits(&self) -> bool {
        let Some(dimensions) = &self.dimensions else {
            return true;
        };

        dimensions.is_within_limits()
    }
}

#[derive(Debug)]
struct FileDimensions {
    width: i64,
    height: i64,
}

impl FileDimensions {
    pub const fn is_within_limits(&self) -> bool {
        self.width < 10_000
            && self.height < 10_000
            && self.width > 0
            && self.height > 0
            && self.width / self.height < 20
            && self.height / self.width < 20
    }
}

#[derive(Debug)]
struct FileInfoWithMedia {
    file_info: FileInfo,
    media: InputMedia,
}

struct Chunked {
    groups: Vec<Vec<FileInfoWithMedia>>,
    failed: Vec<FileGroupFailure>,
}

fn chunk(items: Vec<FileInfoWithMedia>, max_size: Size) -> Chunked {
    let mut failed = Vec::new();
    let mut groups = Vec::new();
    let mut group_size = Size::from_const(0);
    let mut group_items = Vec::new();
    for item in items {
        let path = item.file_info.path.clone();
        let size = Size::from_const(item.file_info.metadata.len().cast_signed());

        if group_items.len() >= 10 {
            groups.push(group_items);
            group_items = Vec::new();
            group_size = Size::from_const(0);
        }

        if size > max_size {
            trace!(?path, ?size, ?max_size, "File is too large");
            failed.push(FileGroupFailure {
                path,
                error: format!("file is too large: {} > {}", size, max_size),
            });
            continue;
        }

        if size + group_size > max_size {
            groups.push(group_items);
            group_size = Size::from_const(0);
            group_items = Vec::new();
        }

        group_items.push(item);
        group_size += size;
    }

    if !group_items.is_empty() {
        groups.push(group_items);
    }

    Chunked { groups, failed }
}

struct FileInfos {
    infos: Vec<FileInfo>,
    failed: Vec<FileGroupFailure>,
}

async fn infos_from_files<TFiles, TFile>(
    dependency_paths: Arc<app_config::common::ProgramPathConfig>,
    files: TFiles,
) -> FileInfos
where
    TFiles: IntoIterator<Item = TFile>,
    TFile: AsRef<Path>,
{
    let failed = Arc::new(Mutex::new(Vec::new()));

    let infos = files
        .into_iter()
        .map(|x| x.as_ref().to_path_buf())
        .map(|file_path| {
            let failed = failed.clone();
            let dependency_paths = dependency_paths.clone();

            async move {
                let mime = {
                    let file_path = file_path.clone();

                    tokio::task::spawn_blocking(move || infer_file_type(&file_path).ok())
                        .await
                        .ok()?
                };

                let metadata = match tokio::fs::metadata(&file_path).await {
                    Ok(meta) => Some(meta),
                    Err(e) => {
                        trace!(?e, "Failed to get metadata for file");
                        failed.lock().await.push(FileGroupFailure {
                            path: file_path.clone(),
                            error: "failed to get metadata for file".to_string(),
                        });

                        None
                    }
                }?;

                let dimensions = if let Some(mime) = &mime
                    && mime.type_() == "image"
                {
                    let info = app_helpers::ffprobe::ffprobe_async(&dependency_paths, &file_path)
                        .await
                        .ok()?;
                    let stream = info.streams.first()?;

                    match (stream.width, stream.height) {
                        (Some(width), Some(height)) => Some(FileDimensions { width, height }),
                        _ => None,
                    }
                } else {
                    None
                };

                Some(FileInfo {
                    path: file_path,
                    mime,
                    metadata,
                    dimensions,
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

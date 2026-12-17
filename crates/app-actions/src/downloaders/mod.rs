pub use downloader::{
    DownloadRequest, DownloadResult, Downloader, DownloaderEntry, DownloaderError,
    DownloaderOptions, DownloaderReturn, DynDownloader, ExceededMaxFilesize,
};

mod downloader;
pub mod handlers;
mod helpers;

pub async fn download_file_with(
    ctx: &crate::ActionCtx,
    downloaders: &[DownloaderEntry],
    request: &DownloadRequest,
) -> DownloaderReturn {
    let downloader = find_downloader(downloaders, request).await.ok_or_else(|| {
        DownloaderError::FallibleFailed(format!(
            "Could not find a downloader that can handle {r:?}",
            r = request,
        ))
    })?;

    downloader.download(ctx, request).await
}

async fn find_downloader(
    downloaders: &[DownloaderEntry],
    request: &DownloadRequest,
) -> Option<DownloaderEntry> {
    if let Some(name) = request.preferred_downloader
        && let Some(downloader) = downloaders.iter().find(|x| x.name() == name)
        && downloader.can_download(request).await
    {
        return Some(downloader.clone());
    }

    for downloader in downloaders {
        if downloader.can_download(request).await {
            return Some(downloader.clone());
        }
    }

    None
}

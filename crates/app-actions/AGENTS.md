# app-actions

Core download/process pipeline. Used by `downloader-cli` and `downloader-worker`. See root `AGENTS.md` for toolchain/build commands.

Pipeline: `extractors` -> `downloaders` -> `fixers` -> `actions`.

## Adding a handler

Each category has an author-facing trait: `Action` (`src/actions/mod.rs`), `Fixer` (`src/fixers/mod.rs`), `Extractor` (`src/extractors/mod.rs`), `Downloader` (`src/downloaders/downloader.rs`). All four extend `HandlerMeta` (`src/handler.rs`). Use plain `async fn` in impls; no `#[async_trait]`.

1. Write `src/<category>/handlers/<name>.rs` with:
   - a unit struct;
   - its own `thiserror` enum, with `impl HandlerError for <Name>Error {}` (override `kind()` to mark failures `Soft`/`Internal`; the default is `UserFacing`). Use `Infallible` if it can't fail;
   - `impl HandlerMeta`: `const NAME` (the `EntryId` name operators pass to `--disable-action-entry <category>:<name>`, case-insensitive - renaming it breaks configs), `description()`, and optionally `can_run(ctx)` for availability checks (dependency present, endpoint configured);
   - `impl <Category>` with `type Error` and the work method.
2. Register it: `pub mod <name>;` plus one line in `all()` in the same `handlers/mod.rs`. Order matters for extractors, because the first one whose `can_handle` matches wins: keep `Fallthrough` last.
3. If the handler needs configuration, add a field to the relevant `app-config` struct and read it from `ActionCtx` (`src/ctx.rs`); nothing reads config globally.

Nothing else needs touching. A blanket impl erases each handler into `Arc<dyn DynAction>` / `DynFixer` / `DynExtractor` / `DynDownloader` (never implement those by hand), and `Actions` (`src/registry.rs`) filters them by `--disable-action-entry` and `can_run`.

Errors: inside a handler they stay fully typed. At the erased boundary they become `ActionError::Handler` / `FixerError::Handler` / `ExtractorError::Handler`, all wrapping `HandlerFailure` (handler `EntryId`, `FailureKind`, boxed source; recover the concrete type with `downcast_ref`). This is the one deliberate `typed-errors` suppression. Keep `#[error(...)]` text user-readable: action, fixer and extractor messages reach end users. Downloaders are the exception: `DownloaderError` is the wire type (serialized between processes), so the erased downloader maps by `kind()` (`Soft` -> `FallibleFailed`), and a downloader whose `type Error = DownloaderError` passes its variant (e.g. `ExceedsMaxFilesize`) through unchanged.

A preferred downloader (`ExtractedInfo::with_preferred_downloader`) is recorded by `NAME` and only used if that downloader is enabled.

## Layout

- `src/extractors/handlers/` - per-site URL -> `ExtractedInfo` (twitter, reddit, youtube, instagram, tiktok, tumblr, threads, bsky, activity_pub, imgur, music, fallthrough).
- `src/downloaders/handlers/` - `yt_dlp`, `generic`, `music`.
- `src/fixers/handlers/` - post-processing (file_name, file_extensions, media_formats, crop_image, crop_video_bars).
- `src/actions/handlers/` - discrete user-triggerable actions (split_scenes, ocr_image, remove_background, compact_media, file_rename_to_id).
- `src/handler.rs` - `HandlerMeta`, `HandlerError`/`FailureKind`/`HandlerFailure`, and the erased `HandlerInfo`/`HandlerCategory` views the registry is generic over.
- `src/downloaders/downloader.rs` - the `Downloader` trait with `DownloadRequest`/`DownloadResult` (mutually referencing, so they share one module). `extractors` depends on `downloaders`, never the reverse: build requests with `ExtractedInfo::download_requests`.
- `src/common/` - shared types (`TaskFallible`).
- `src/ctx.rs` - `ActionCtx`: the config handlers read (endpoints, dependency paths, request settings, trash), built once by the bin and passed in.
- `src/registry.rs` - `Actions`: the entrypoint bins use; holds the `ActionCtx` and the disabled entries.

`Actions::download_file()`, `Actions::fix_file()` and `Actions::extract_info()` are the public entrypoints.

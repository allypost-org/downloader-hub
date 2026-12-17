# app-actions

Core download/process pipeline. Used by `downloader-cli` and `downloader-worker`. See root `AGENTS.md` for toolchain/build commands.

Pipeline: `extractors` -> `downloaders` -> `fixers` -> `actions`.

## Adding a handler

Each category (`extractors`, `downloaders`, `fixers`, `actions`) has a trait in `src/<category>/mod.rs` (`Downloader` lives in `src/downloaders/downloader.rs`) and a static `ALL_*` registry built by `all_*()` in `src/<category>/handlers/mod.rs`.

1. Write the handler in `src/<category>/handlers/<name>.rs`: a unit struct implementing the trait with `#[typetag::serde]`. The typetag name (the struct name) is the handler's `EntryId` name, which operators use with `--disable-action-entry <category>:<name>` (case-insensitive).
2. Register it: `pub mod <name>;` plus one line in `all_*()` in the same `handlers/mod.rs`. Order matters for extractors, because the first one whose `can_handle` matches wins: keep `Fallthrough` last.
3. Give its failures a typed error (no strings - see the root `AGENTS.md` and the `typed-errors` semguard rule):
   - Action: define `<Name>Error` in `src/actions/common/action_failure.rs`, add an `ActionFailure` variant for it, and add `impl From<<Name>Error> for ActionError` in `action_error.rs`.
   - Extractor: define `<Name>Error` in `src/extractors/common/extractor_failure.rs`, add an `ExtractorError` variant in `extractor_error.rs`, and re-export it from `extractors/common/mod.rs` and `extractors/mod.rs`.
   - Fixer: define it in `src/fixers/common/fix_failure.rs`, add a `FixFailure` variant, and add an `IntoFixerReturn` impl in `fixers/common/fixer_return.rs`.
   - Downloader: `DownloaderError` is serialized over the wire, so it carries text; keep a typed handler error (e.g. `MusicError` next to its handler) and convert at the trait boundary.

   The error types live in `common/` rather than next to the handler because the aggregate enum names them and handlers already depend on `common/`; defining them in `handlers/` is a module cycle (`structure/no-module-cycles`). Keep the `#[error(...)]` text user-readable: `ActionFailure`, `FixFailure` and `ExtractorError` messages reach end users.
4. If the handler needs configuration, add a field to the relevant `app-config` struct and read it from `ActionCtx` (`src/ctx.rs`); nothing reads config globally.

Nothing else needs touching: `Actions` (`src/registry.rs`) iterates `ALL_*`, filtering by `--disable-action-entry` and the handler's `can_run`/`can_handle`.

## Layout

- `src/extractors/handlers/` - per-site URL -> `ExtractedInfo` (twitter, reddit, youtube, instagram, tiktok, tumblr, threads, bsky, activity_pub, imgur, music, fallthrough).
- `src/downloaders/handlers/` - `yt_dlp`, `generic`, `music`.
- `src/fixers/handlers/` - post-processing (file_name, file_extensions, media_formats, crop_image, crop_video_bars).
- `src/actions/handlers/` - discrete user-triggerable actions (split_scenes, ocr_image, remove_background, compact_media, file_rename_to_id).
- `src/downloaders/downloader.rs` - the `Downloader` trait with `DownloadRequest`/`DownloadResult` (mutually referencing, so they share one module). `extractors` depends on `downloaders`, never the reverse: build requests with `ExtractedInfo::download_requests`.
- `src/common/` - shared types (`TaskFallible`).
- `src/ctx.rs` - `ActionCtx`: the config handlers read (endpoints, dependency paths, request settings, trash), built once by the bin and passed in.
- `src/registry.rs` - `Actions`: the entrypoint bins use; holds the `ActionCtx` and the disabled entries.

`Actions::download_file()`, `Actions::fix_file()` and `Actions::extract_info()` are the public entrypoints.

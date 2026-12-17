#![allow(
    clippy::unused_async_trait_impl,
    reason = "handler trait methods are async by contract; simple handlers needn't await anything"
)]

pub mod actions;
pub(crate) mod common;
pub mod ctx;
pub mod downloaders;
pub mod extractors;
pub mod fixers;
pub mod handler;
pub mod registry;

pub use ctx::ActionCtx;
pub use registry::Actions;

//! `watch` subcommands and bounded `--watch` loops (`notify` + poll fallback).

mod dir;
mod doc;
mod watch_core;

pub use dir::run_validate_dir_watch;
pub use doc::run_doc_watch_with_ctrl_c;
pub(crate) use watch_core::spawn_fs_notify_channel;
pub use watch_core::{
    run_watch_with_ctrl_c, WatchLoopOptions, DEFAULT_WATCH_DEBOUNCE_MS, DEFAULT_WATCH_INTERVAL_MS,
    MAX_WATCH_DEBOUNCE_MS, MAX_WATCH_INTERVAL_MS, MIN_WATCH_DEBOUNCE_MS, MIN_WATCH_INTERVAL_MS,
};

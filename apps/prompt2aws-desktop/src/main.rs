//! Desktop host binary entrypoint (`apps/prompt2aws-desktop`).
//!
//! Launches in-process `DesktopIpcBridge` (zero TCP server by default).
//! Full Tauri v2 native WebView2 window bundling on Windows uses MSVC (`phase-9` §2.0).

use std::process::ExitCode;
use std::sync::Arc;

use p2a_infrastructure::{log_redacted_stderr, P2aConfig, RuntimeWiring};
use prompt2aws_desktop::DesktopIpcBridge;

fn main() -> ExitCode {
    let cfg = P2aConfig::default().with_env_overrides();
    let wiring = match RuntimeWiring::initialize(cfg) {
        Ok(w) => Arc::new(w),
        Err(err) => {
            log_redacted_stderr("ERROR", "desktop", &err.to_string());
            return ExitCode::from(2);
        }
    };
    let _bridge = DesktopIpcBridge::new(wiring);
    log_redacted_stderr(
        "INFO",
        "desktop",
        "prompt2aws-desktop in-process IPC bridge initialized (local-only, zero TCP port opened)",
    );
    ExitCode::SUCCESS
}

//! Desktop host binary entrypoint (`apps/prompt2aws-desktop`).
//!
//! Launches in-process `DesktopIpcBridge` via the single composition root `AppContainer`
//! (zero TCP server by default).
//! Full Tauri v2 native WebView2 window bundling on Windows uses MSVC (`phase-9` §2.0).

use std::process::ExitCode;

use p2a_infrastructure::{log_redacted_stderr, AppContainer, AppContainerConfig, P2aConfig};
use prompt2aws_desktop::DesktopIpcBridge;

fn main() -> ExitCode {
    let cfg = P2aConfig::default().with_env_overrides();
    let container = match AppContainer::build(AppContainerConfig::from_p2a_config(cfg)) {
        Ok(c) => c,
        Err(err) => {
            log_redacted_stderr("ERROR", "desktop", &err.to_string());
            return ExitCode::from(2);
        }
    };
    let _bridge = DesktopIpcBridge::from_container(&container);
    log_redacted_stderr(
        "INFO",
        "desktop",
        "prompt2aws-desktop in-process IPC bridge initialized (local-only, zero TCP port opened)",
    );
    ExitCode::SUCCESS
}

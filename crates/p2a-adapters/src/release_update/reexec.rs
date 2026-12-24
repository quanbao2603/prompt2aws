//! Strictly bounded, zero-shell replacement executable spawner for post-update restart (`v0.2.0`).
//!
//! Uses `std::process::Command::new(exe_path)` directly with an explicit argument vector
//! (never invokes `sh`, `cmd`, or `powershell`). Allowlisted in Gate 5 alongside `iac_sandbox.rs`.

use std::ffi::OsString;
use std::path::Path;

use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

/// Spawns `exe_path` with `args` directly without a shell and returns the child PID.
pub fn spawn_replacement_executable(exe_path: &Path, args: &[OsString]) -> Result<u32, PortError> {
    if !exe_path.is_file() {
        return Err(PortError::new(
            port_error_codes::NOT_FOUND,
            PortErrorCategory::NotFound,
            format!(
                "replacement executable '{}' does not exist",
                exe_path.display()
            ),
            false,
        ));
    }
    let mut cmd = std::process::Command::new(exe_path);
    cmd.args(args);
    let child = cmd.spawn().map_err(|err| {
        PortError::new(
            port_error_codes::INTERNAL,
            PortErrorCategory::Internal,
            format!(
                "failed to spawn replacement executable '{}': {err}",
                exe_path.display()
            ),
            false,
        )
    })?;
    Ok(child.id())
}

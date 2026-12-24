//! Bounded, symlink-safe CLI policy waiver loader (`C1-4`).
//!
//! Reads `.yaml` / `.yml` / `.json` waiver files (`<= 512 KiB`) through `input_fs_guard`
//! and delegates schema, uniqueness, expiry, and secret redaction to `p2a_application`.

use std::path::Path;

use p2a_application::{parse_trusted_waivers_str, PolicyWaiver, MAX_WAIVERS_FILE_BYTES};

use crate::commands::input::read_bounded_file_bytes;
use crate::commands::CliFailure;

/// Loads and validates policy waivers from a regular non-symlink `.yaml`/`.yml`/`.json` file
/// via [`WaiverService`].
pub fn load_waivers_file(path: &Path) -> Result<Vec<PolicyWaiver>, CliFailure> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "yaml" | "yml" | "json") {
        return Err(CliFailure::runtime(format!(
            "unsupported waivers file extension '.{ext}' for '{}'; expected .yaml, .yml, or .json",
            path.display()
        )));
    }
    let bytes = read_bounded_file_bytes(path, MAX_WAIVERS_FILE_BYTES, "waivers file")?;
    let raw = std::str::from_utf8(&bytes)
        .map_err(|_| CliFailure::runtime("waivers file must be valid UTF-8"))?;
    parse_trusted_waivers_str(raw).map_err(|err| CliFailure::from_application_error(&err))
}

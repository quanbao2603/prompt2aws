//! Atomic, symlink-safe workspace policy waiver repository implementing
//! `p2a_ports::WorkspaceWaiverPort` (`ADR-023`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_ports::{
    port_error_codes, EntropySourcePort, PortError, PortErrorCategory, WorkspaceWaiverPort,
    WorkspaceWaiverRecord,
};
use p2a_security::{OsEntropySource, Redactor};
use serde::Deserialize;

use crate::workspace_fs_guard::{
    inspect_non_symlink_root, normalize_workspace_rel_segments, read_bounded_regular_utf8,
    walk_create_parent_no_symlink, walk_existing_file_no_symlink, write_file_bytes_atomic,
    WalkOutcome,
};

/// Maximum number of waivers accepted in a single policy waiver file (`CM-1`).
pub const MAX_WAIVERS_COUNT: usize = 100;
/// Maximum UTF-8 byte size for a waiver policy file (`512 KiB`).
pub const MAX_WAIVERS_FILE_BYTES: usize = 512 * 1024;
/// Supported schema version for object-wrapped waiver files (`{ schema_version: 1, waivers: [...] }`).
pub const WAIVERS_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaiverFileEnvelope {
    schema_version: u32,
    waivers: Vec<WorkspaceWaiverRecord>,
}

/// Workspace-confined, symlink-safe YAML/JSON repository for policy waivers.
#[derive(Clone)]
pub struct WorkspaceWaiverRepo {
    root: PathBuf,
    entropy: Arc<dyn EntropySourcePort>,
}

impl std::fmt::Debug for WorkspaceWaiverRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceWaiverRepo")
            .field("root", &self.root)
            .finish()
    }
}

impl WorkspaceWaiverRepo {
    pub fn new(root: impl Into<PathBuf>, entropy: Arc<dyn EntropySourcePort>) -> Self {
        Self {
            root: root.into(),
            entropy,
        }
    }

    pub fn with_os_entropy(root: impl Into<PathBuf>) -> Self {
        Self::new(root, Arc::new(OsEntropySource))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl WorkspaceWaiverPort for WorkspaceWaiverRepo {
    fn load_waivers(
        &self,
        rel_path: &str,
    ) -> Result<(bool, Vec<WorkspaceWaiverRecord>), PortError> {
        let segs = validate_waiver_rel_path(rel_path)?;
        let Some(canon_root) = inspect_non_symlink_root(&self.root)? else {
            return Ok((false, Vec::new()));
        };
        match walk_existing_file_no_symlink(&canon_root, &segs, rel_path)? {
            WalkOutcome::Missing => Ok((false, Vec::new())),
            WalkOutcome::NotRegularFile => Err(PortError::policy_denied(format!(
                "waivers file '{rel_path}' must be a regular non-symlink file"
            ))),
            WalkOutcome::RegularFile(canon_file) => {
                let raw = read_bounded_regular_utf8(&canon_file, MAX_WAIVERS_FILE_BYTES, rel_path)?;
                let parsed = parse_waivers_str(&raw)?;
                Ok((true, parsed))
            }
        }
    }

    fn save_waivers_atomic(
        &self,
        rel_path: &str,
        waivers: &[WorkspaceWaiverRecord],
    ) -> Result<(), PortError> {
        let segs = validate_waiver_rel_path(rel_path)?;
        let cleaned = validate_and_redact_waivers(waivers)?;
        let rendered = render_waivers_payload(rel_path, &cleaned)?;

        let Some(canon_root) = inspect_non_symlink_root(&self.root)? else {
            return Err(PortError::not_found(format!(
                "workspace root '{}' does not exist",
                self.root.display()
            )));
        };
        let Some((file_seg, dir_segs)) = segs.split_last() else {
            return Err(PortError::invalid_input("invalid waivers file path"));
        };
        let canon_parent = walk_create_parent_no_symlink(&canon_root, dir_segs, rel_path)?;
        let target = canon_parent.join(file_seg);
        write_file_bytes_atomic(&target, rendered.as_bytes(), self.entropy.as_ref())
    }
}

fn validate_waiver_rel_path(rel_path: &str) -> Result<Vec<String>, PortError> {
    let segs = normalize_workspace_rel_segments(rel_path)?;
    let Some(file_seg) = segs.last() else {
        return Err(PortError::invalid_input("invalid waivers file path"));
    };
    let lower = file_seg.to_ascii_lowercase();
    if !(lower.ends_with(".yaml") || lower.ends_with(".yml") || lower.ends_with(".json")) {
        return Err(PortError::invalid_input(
            "waivers file path must end with .yaml, .yml, or .json",
        ));
    }
    Ok(segs)
}

fn parse_waivers_str(raw: &str) -> Result<Vec<WorkspaceWaiverRecord>, PortError> {
    if raw.len() > MAX_WAIVERS_FILE_BYTES {
        return Err(PortError::new(
            port_error_codes::SIZE_LIMIT,
            PortErrorCategory::SizeLimit,
            format!(
                "waivers payload ({} bytes) exceeds maximum {MAX_WAIVERS_FILE_BYTES} bytes",
                raw.len()
            ),
            false,
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PortError::invalid_input(
            "waivers payload must not be empty",
        ));
    }

    let yaml_opts = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
        strict_booleans: true,
        budget: serde_saphyr::budget! {
            max_depth: 32,
            max_documents: 1,
        },
    };
    let json_val: serde_json::Value =
        serde_saphyr::from_str_with_options(trimmed, yaml_opts.clone()).map_err(|err| {
            PortError::invalid_input(format!("failed parsing waivers YAML/JSON: {err}"))
        })?;

    let raw_waivers: Vec<WorkspaceWaiverRecord> = if json_val.is_array() {
        serde_saphyr::from_str_with_options(trimmed, yaml_opts)
            .map_err(|err| PortError::invalid_input(format!("invalid waiver array entry: {err}")))?
    } else if json_val.is_object() {
        let envelope: WaiverFileEnvelope = serde_saphyr::from_str_with_options(trimmed, yaml_opts)
            .map_err(|err| {
                PortError::invalid_input(format!(
                    "invalid waiver envelope (expected schema_version + waivers): {err}"
                ))
            })?;
        if envelope.schema_version != WAIVERS_SCHEMA_VERSION {
            return Err(PortError::invalid_input(format!(
                "unsupported waiver schema_version {}; expected {WAIVERS_SCHEMA_VERSION}",
                envelope.schema_version
            )));
        }
        envelope.waivers
    } else {
        return Err(PortError::invalid_input(
            "waivers payload must be a list or { schema_version: 1, waivers: [...] } object",
        ));
    };

    validate_and_redact_waivers(&raw_waivers)
}

fn validate_and_redact_waivers(
    waivers: &[WorkspaceWaiverRecord],
) -> Result<Vec<WorkspaceWaiverRecord>, PortError> {
    if waivers.len() > MAX_WAIVERS_COUNT {
        return Err(PortError::new(
            port_error_codes::SIZE_LIMIT,
            PortErrorCategory::SizeLimit,
            format!(
                "waivers count {} exceeds maximum {MAX_WAIVERS_COUNT}",
                waivers.len()
            ),
            false,
        ));
    }

    let redactor = Redactor::new();
    let mut seen_waiver_ids = BTreeSet::new();
    let mut seen_finding_ids = BTreeSet::new();
    let mut cleaned = Vec::with_capacity(waivers.len());

    for w in waivers {
        let waiver_id = w.waiver_id.trim().to_string();
        let finding_id = w.finding_id.trim().to_string();
        let reason_trimmed = w.reason.trim();
        let owner_trimmed = w.owner.trim();
        let approved_by_trimmed = w.approved_by.trim();

        if waiver_id.is_empty()
            || finding_id.is_empty()
            || reason_trimmed.is_empty()
            || owner_trimmed.is_empty()
        {
            return Err(PortError::invalid_input(
                "waiver requires non-empty waiver_id, finding_id, reason, and owner",
            ));
        }
        if w.expires_at_epoch_secs <= w.created_at_epoch_secs {
            return Err(PortError::invalid_input(format!(
                "waiver '{waiver_id}' expires_at_epoch_secs ({}) must be greater than created_at_epoch_secs ({})",
                w.expires_at_epoch_secs, w.created_at_epoch_secs
            )));
        }
        if !seen_waiver_ids.insert(waiver_id.clone()) {
            return Err(PortError::invalid_input(format!(
                "duplicate waiver_id '{waiver_id}'"
            )));
        }
        if !seen_finding_ids.insert(finding_id.clone()) {
            return Err(PortError::invalid_input(format!(
                "duplicate waiver targeting finding_id '{finding_id}'"
            )));
        }

        let (reason, _) = redactor.redact_text(reason_trimmed);
        let (owner, _) = redactor.redact_text(owner_trimmed);
        let (approved_by, _) = redactor.redact_text(approved_by_trimmed);

        cleaned.push(WorkspaceWaiverRecord {
            waiver_id,
            finding_id,
            reason,
            owner,
            created_at_epoch_secs: w.created_at_epoch_secs,
            expires_at_epoch_secs: w.expires_at_epoch_secs,
            approved_by,
            source_revision: w.source_revision,
        });
    }
    Ok(cleaned)
}

fn render_waivers_payload(
    rel_path: &str,
    waivers: &[WorkspaceWaiverRecord],
) -> Result<String, PortError> {
    let is_json = rel_path.trim().to_ascii_lowercase().ends_with(".json");
    let rendered = if is_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "schema_version": WAIVERS_SCHEMA_VERSION,
            "waivers": waivers
        }))
        .map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed serializing waivers JSON: {e}"),
                false,
            )
        })?
    } else if waivers.is_empty() {
        format!("schema_version: {WAIVERS_SCHEMA_VERSION}\nwaivers: []\n")
    } else {
        let mut out = format!("schema_version: {WAIVERS_SCHEMA_VERSION}\nwaivers:\n");
        for w in waivers {
            let wid = serde_json::to_string(&w.waiver_id).unwrap_or_default();
            let fid = serde_json::to_string(&w.finding_id).unwrap_or_default();
            let reason = serde_json::to_string(&w.reason).unwrap_or_default();
            let owner = serde_json::to_string(&w.owner).unwrap_or_default();
            let approved_by = serde_json::to_string(&w.approved_by).unwrap_or_default();
            out.push_str(&format!(
                "  - waiver_id: {wid}\n    finding_id: {fid}\n    reason: {reason}\n    owner: {owner}\n    created_at_epoch_secs: {}\n    expires_at_epoch_secs: {}\n    approved_by: {approved_by}\n    source_revision: {}\n",
                w.created_at_epoch_secs, w.expires_at_epoch_secs, w.source_revision
            ));
        }
        out
    };
    if rendered.len() > MAX_WAIVERS_FILE_BYTES {
        return Err(PortError::new(
            port_error_codes::SIZE_LIMIT,
            PortErrorCategory::SizeLimit,
            format!("rendered waivers file exceeds {MAX_WAIVERS_FILE_BYTES} byte limit"),
            false,
        ));
    }
    let _ = parse_waivers_str(&rendered)?;
    Ok(rendered)
}

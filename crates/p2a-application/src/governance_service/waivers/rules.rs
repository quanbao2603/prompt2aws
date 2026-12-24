//! Pure trusted policy waiver parsing, structural validation, and redaction (`CM-1`).
//!
//! Zero filesystem, OS, or runtime dependencies: callers read bounded workspace/CLI files
//! and pass UTF-8 content here for deterministic validation.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use p2a_ports::{PortErrorCategory, WorkspaceFileReadPort};
use p2a_security_core::Redactor;
use p2a_well_architected::PolicyWaiver;
use serde::Deserialize;

use super::models::DEFAULT_WAIVERS_REL_PATH;
use crate::workspace_policy::{MAX_WORKSPACE_POLICY_BYTES, WORKSPACE_POLICY_REL_PATH};
use crate::ApplicationError;

/// Maximum number of waivers accepted in a single policy waiver set (`CM-1`).
pub const MAX_WAIVERS_COUNT: usize = 100;
/// Maximum UTF-8 byte size for a waiver policy file (`512 KiB`).
pub const MAX_WAIVERS_FILE_BYTES: usize = 512 * 1024;
/// Supported schema version for object-wrapped waiver files (`{ schema_version: 1, waivers: [...] }`).
pub const WAIVERS_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaiverFileEnvelope {
    schema_version: u32,
    waivers: Vec<PolicyWaiver>,
}

/// Parses and validates a YAML or JSON waiver payload (`[...]` or `{ schema_version: 1, waivers: [...] }`).
///
/// Enforces:
/// - `<= MAX_WAIVERS_FILE_BYTES` and `<= MAX_WAIVERS_COUNT` (`100`)
/// - `schema_version == 1` when wrapped in an object (rejecting unknown envelope fields)
/// - non-empty `waiver_id`, `finding_id`, `reason`, and `owner`
/// - `expires_at_epoch_secs > created_at_epoch_secs`
/// - unique `waiver_id` and unique target `finding_id`
/// - secret redaction on `reason` and `owner`/`approved_by`
pub fn parse_trusted_waivers_str(raw: &str) -> Result<Vec<PolicyWaiver>, ApplicationError> {
    if raw.len() > MAX_WAIVERS_FILE_BYTES {
        return Err(ApplicationError::InvalidInput {
            code: "WAIVER_FILE_TOO_LARGE",
            message: format!(
                "waivers payload ({} bytes) exceeds maximum {MAX_WAIVERS_FILE_BYTES} bytes",
                raw.len()
            ),
        });
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_WAIVER_FORMAT",
            message: "waivers payload must not be empty".to_string(),
        });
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
            ApplicationError::InvalidInput {
                code: "INVALID_WAIVER_FORMAT",
                message: format!("failed parsing waivers YAML/JSON: {err}"),
            }
        })?;

    let raw_waivers: Vec<PolicyWaiver> = if json_val.is_array() {
        serde_saphyr::from_str_with_options(trimmed, yaml_opts).map_err(|err| {
            ApplicationError::InvalidInput {
                code: "INVALID_WAIVER_FORMAT",
                message: format!("invalid waiver array entry: {err}"),
            }
        })?
    } else if json_val.is_object() {
        let envelope: WaiverFileEnvelope = serde_saphyr::from_str_with_options(trimmed, yaml_opts)
            .map_err(|err| ApplicationError::InvalidInput {
                code: "INVALID_WAIVER_FORMAT",
                message: format!(
                    "invalid waiver envelope (expected schema_version + waivers): {err}"
                ),
            })?;
        if envelope.schema_version != WAIVERS_SCHEMA_VERSION {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_WAIVER_SCHEMA_VERSION",
                message: format!(
                    "unsupported waiver schema_version {}; expected {WAIVERS_SCHEMA_VERSION}",
                    envelope.schema_version
                ),
            });
        }
        envelope.waivers
    } else {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_WAIVER_FORMAT",
            message:
                "waivers payload must be a list or { schema_version: 1, waivers: [...] } object"
                    .to_string(),
        });
    };

    validate_and_redact_waivers(raw_waivers)
}

/// Validates structural invariants, uniqueness, and secret redaction on parsed `PolicyWaiver` entries.
pub fn validate_and_redact_waivers(
    waivers: Vec<PolicyWaiver>,
) -> Result<Vec<PolicyWaiver>, ApplicationError> {
    if waivers.len() > MAX_WAIVERS_COUNT {
        return Err(ApplicationError::InvalidInput {
            code: "WAIVER_LIMIT_EXCEEDED",
            message: format!(
                "waivers count {} exceeds maximum {MAX_WAIVERS_COUNT}",
                waivers.len()
            ),
        });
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
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_WAIVER",
                message: "waiver requires non-empty waiver_id, finding_id, reason, and owner"
                    .to_string(),
            });
        }
        if w.expires_at_epoch_secs <= w.created_at_epoch_secs {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_WAIVER_EXPIRY",
                message: format!(
                    "waiver '{waiver_id}' expires_at_epoch_secs ({}) must be greater than created_at_epoch_secs ({})",
                    w.expires_at_epoch_secs, w.created_at_epoch_secs
                ),
            });
        }
        if !seen_waiver_ids.insert(waiver_id.clone()) {
            return Err(ApplicationError::InvalidInput {
                code: "DUPLICATE_WAIVER_ID",
                message: format!("duplicate waiver_id '{waiver_id}'"),
            });
        }
        if !seen_finding_ids.insert(finding_id.clone()) {
            return Err(ApplicationError::InvalidInput {
                code: "DUPLICATE_WAIVER_TARGET",
                message: format!("duplicate waiver targeting finding_id '{finding_id}'"),
            });
        }

        let (reason, _) = redactor.redact_text(reason_trimmed);
        let (owner, _) = redactor.redact_text(owner_trimmed);
        let (approved_by, _) = redactor.redact_text(approved_by_trimmed);

        cleaned.push(PolicyWaiver {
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

/// Filters trusted waivers by optional `requested_ids` and optionally enforces
/// `waiver.source_revision == doc_revision` so stale or unknown waivers fail loudly.
pub fn select_waivers_for_document(
    trusted: Vec<PolicyWaiver>,
    doc_revision: u64,
    requested_ids: Option<&[String]>,
    enforce_source_revision: bool,
) -> Result<Vec<PolicyWaiver>, ApplicationError> {
    let selected = match requested_ids {
        None => trusted,
        Some(ids) => {
            if ids.len() > MAX_WAIVERS_COUNT {
                return Err(ApplicationError::InvalidInput {
                    code: "WAIVER_LIMIT_EXCEEDED",
                    message: format!(
                        "requested waiver_ids count {} exceeds maximum {MAX_WAIVERS_COUNT}",
                        ids.len()
                    ),
                });
            }
            let by_id: BTreeMap<String, PolicyWaiver> = trusted
                .into_iter()
                .map(|w| (w.waiver_id.clone(), w))
                .collect();
            let mut seen_req = BTreeSet::new();
            let mut out = Vec::with_capacity(ids.len());
            for raw_id in ids {
                let id = raw_id.trim();
                if id.is_empty() {
                    return Err(ApplicationError::InvalidInput {
                        code: "INVALID_WAIVER_ID",
                        message: "waiver_ids entries must not be empty".to_string(),
                    });
                }
                if !seen_req.insert(id.to_string()) {
                    return Err(ApplicationError::InvalidInput {
                        code: "DUPLICATE_WAIVER_ID",
                        message: format!("duplicate requested waiver_id '{id}'"),
                    });
                }
                let Some(w) = by_id.get(id) else {
                    return Err(ApplicationError::InvalidInput {
                        code: "UNKNOWN_WAIVER_ID",
                        message: format!(
                            "unknown waiver_id '{id}' not present in trusted workspace waivers"
                        ),
                    });
                };
                out.push(w.clone());
            }
            out
        }
    };

    if enforce_source_revision {
        for w in &selected {
            if w.source_revision != doc_revision {
                return Err(ApplicationError::InvalidInput {
                    code: "STALE_WAIVER_REVISION",
                    message: format!(
                        "waiver '{}' targets source_revision {}, but document is at revision {doc_revision}",
                        w.waiver_id, w.source_revision
                    ),
                });
            }
        }
    }

    Ok(selected)
}

/// Extracts `governance.default_waivers_file` from `.prompt2aws/mcp-policy.yaml` YAML text
/// after structural validation (syntax, schema_version, unknown fields, and traversal guards).
pub fn extract_policy_default_waivers_file(raw: &str) -> Result<Option<String>, ApplicationError> {
    extract_policy_default_waivers_file_with_catalog(raw, None)
}

/// Extracts `governance.default_waivers_file` after full validation against an optional
/// injected [`crate::workspace_policy::ToolCatalogView`].
pub fn extract_policy_default_waivers_file_with_catalog(
    raw: &str,
    catalog: Option<&crate::workspace_policy::ToolCatalogView>,
) -> Result<Option<String>, ApplicationError> {
    let spec = crate::workspace_policy::WorkspacePolicySpec::parse_yaml_with_catalog(raw, catalog)?;
    Ok(spec.governance.default_waivers_file)
}

/// Resolves ONLY explicitly configured `governance.default_waivers_file` from workspace policy.
pub(super) fn resolve_configured_waivers_rel_path(
    files: Option<&Arc<dyn WorkspaceFileReadPort>>,
) -> Result<Option<String>, ApplicationError> {
    let Some(files) = files else {
        return Ok(None);
    };
    match files.read_bounded_rel_file(WORKSPACE_POLICY_REL_PATH, MAX_WORKSPACE_POLICY_BYTES) {
        Ok(raw) => extract_policy_default_waivers_file(&raw),
        Err(err) if err.category == PortErrorCategory::NotFound => Ok(None),
        Err(err) => Err(ApplicationError::Port(err)),
    }
}

/// Resolves effective waivers file path honoring explicit path -> workspace policy default -> standard path.
pub(super) fn resolve_target_rel_path(
    files: Option<&Arc<dyn WorkspaceFileReadPort>>,
    explicit_rel_path: Option<&str>,
    require_configured: bool,
) -> Result<String, ApplicationError> {
    if let Some(p) = explicit_rel_path.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(p.to_string());
    }
    if let Some(configured) = resolve_configured_waivers_rel_path(files)? {
        return Ok(configured);
    }
    if require_configured {
        return Err(ApplicationError::InvalidInput {
            code: "WAIVERS_NOT_CONFIGURED",
            message:
                "governance.default_waivers_file is not configured in .prompt2aws/mcp-policy.yaml"
                    .to_string(),
        });
    }
    Ok(DEFAULT_WAIVERS_REL_PATH.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_envelope_and_redacts_secrets_and_checks_revision(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let yaml = r#"
schema_version: 1
waivers:
  - waiver_id: wvr-1
    finding_id: f-1
    reason: "Allowed temporarily; token AKIAIOSFODNN7EXAMPLE scrubbed"
    owner: secops
    created_at_epoch_secs: 1700000000
    expires_at_epoch_secs: 1700086400
    approved_by: lead
    source_revision: 2
"#;
        let parsed = parse_trusted_waivers_str(yaml)?;
        assert_eq!(parsed.len(), 1);
        assert!(!parsed[0].reason.contains("AKIAIOSFODNN7EXAMPLE"));

        let ok = select_waivers_for_document(parsed.clone(), 2, Some(&["wvr-1".to_string()]), true);
        assert!(ok.is_ok());

        let stale =
            select_waivers_for_document(parsed.clone(), 3, Some(&["wvr-1".to_string()]), true);
        assert!(matches!(
            stale,
            Err(ApplicationError::InvalidInput {
                code: "STALE_WAIVER_REVISION",
                ..
            })
        ));

        let unknown = select_waivers_for_document(parsed, 2, Some(&["missing".to_string()]), true);
        assert!(matches!(
            unknown,
            Err(ApplicationError::InvalidInput {
                code: "UNKNOWN_WAIVER_ID",
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn rejects_bad_schema_duplicate_ids_and_over_limit() {
        let bad_ver = r#"
schema_version: 2
waivers: []
"#;
        assert!(matches!(
            parse_trusted_waivers_str(bad_ver),
            Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_WAIVER_SCHEMA_VERSION",
                ..
            })
        ));

        let dup_target = r#"[
  {
    "waiver_id": "w-1",
    "finding_id": "same-f",
    "reason": "r1",
    "owner": "o1",
    "created_at_epoch_secs": 10,
    "expires_at_epoch_secs": 20,
    "approved_by": "a",
    "source_revision": 0
  },
  {
    "waiver_id": "w-2",
    "finding_id": "same-f",
    "reason": "r2",
    "owner": "o2",
    "created_at_epoch_secs": 10,
    "expires_at_epoch_secs": 20,
    "approved_by": "a",
    "source_revision": 0
  }
]"#;
        assert!(matches!(
            parse_trusted_waivers_str(dup_target),
            Err(ApplicationError::InvalidInput {
                code: "DUPLICATE_WAIVER_TARGET",
                ..
            })
        ));

        let dup_yaml_keys = r#"
schema_version: 1
schema_version: 1
waivers: []
"#;
        assert!(parse_trusted_waivers_str(dup_yaml_keys).is_err());
    }
}

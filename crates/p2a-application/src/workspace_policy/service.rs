//! Workspace policy loading, sticky fail-closed tamper tracking, DIP tool evaluation,
//! and governance severity threshold enforcement (`S2-4`, `S2-7` #4).

use p2a_ports::{PortErrorCategory, WorkspaceFileReadPort};
use sha2::{Digest, Sha256};

use super::catalog::ToolCatalogView;
use super::intersect::{
    enforce_governance_fail_on, intersect_mcp_policy_with_catalog, McpPolicyRequest,
};
use super::{
    EffectiveMcpPolicy, GovernanceFailOn, WorkspacePolicySpec, MAX_WORKSPACE_POLICY_BYTES,
    WORKSPACE_POLICY_REL_PATH,
};
use crate::ApplicationError;

/// Sticky snapshot status returned when checking `.prompt2aws/mcp-policy.yaml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StickyPolicyStatus {
    /// Policy did not exist and remains absent.
    Absent,
    /// Policy bytes matched the previously evaluated SHA-256 digest without changes.
    Unchanged,
    /// Policy loaded and validated successfully against `ToolCatalogView`.
    Active,
    /// Policy read, parse, or evaluation failed; caller MUST remain fail-closed (`allow_mutations = false`).
    FailedClosed,
}

/// Sticky fail-closed state tracker for `.prompt2aws/mcp-policy.yaml` (`M-P1-3`, `S2-7`).
#[derive(Debug, Clone)]
pub struct StickyPolicySnapshot {
    pub status: StickyPolicyStatus,
    pub policy_spec: Option<WorkspacePolicySpec>,
    pub effective_policy: EffectiveMcpPolicy,
    pub last_sha256: Option<[u8; 32]>,
    pub ever_loaded_policy: bool,
    pub failed_closed: bool,
    pub failure_code: Option<&'static str>,
    pub failure_reason: Option<String>,
}

impl Default for StickyPolicySnapshot {
    fn default() -> Self {
        Self {
            status: StickyPolicyStatus::Absent,
            policy_spec: None,
            effective_policy: EffectiveMcpPolicy::fail_closed_empty(),
            last_sha256: None,
            ever_loaded_policy: false,
            failed_closed: false,
            failure_code: None,
            failure_reason: None,
        }
    }
}

/// Application service managing `.prompt2aws/mcp-policy.yaml` reads (via `WorkspaceFileReadPort`),
/// DIP tool catalog evaluation (`ToolCatalogView`), sticky fail-closed tamper/corruption detection,
/// and CLI/Server/MCP governance threshold evaluation (`S2-4`, `S2-7`).
#[derive(Debug, Clone, Default)]
pub struct WorkspacePolicyService;

impl WorkspacePolicyService {
    pub fn new() -> Self {
        Self
    }

    /// Reads and strictly validates `.prompt2aws/mcp-policy.yaml` through [`WorkspaceFileReadPort`].
    ///
    /// Returns `Ok(None)` ONLY when the policy file is absent (`NotFound`). Rejects oversized,
    /// symlinked, duplicate-key, malformed, or catalog-violating policy files fail-closed.
    pub fn load_workspace_policy(
        &self,
        files: &dyn WorkspaceFileReadPort,
        catalog: Option<&ToolCatalogView>,
    ) -> Result<Option<WorkspacePolicySpec>, ApplicationError> {
        let raw_opt = match files
            .read_bounded_rel_file(WORKSPACE_POLICY_REL_PATH, MAX_WORKSPACE_POLICY_BYTES)
        {
            Ok(raw) => Some(raw),
            Err(err) if err.category == PortErrorCategory::NotFound => None,
            Err(err) => return Err(ApplicationError::Port(err)),
        };
        let Some(raw) = raw_opt else {
            return Ok(None);
        };
        WorkspacePolicySpec::parse_yaml_with_catalog(&raw, catalog).map(Some)
    }

    /// Evaluates startup flags against an optional validated policy using only an injected
    /// [`ToolCatalogView`] (zero hardcoded MCP tool names inside `p2a-application`).
    pub fn evaluate_tools(
        &self,
        request: &McpPolicyRequest,
        policy: Option<&WorkspacePolicySpec>,
        catalog: &ToolCatalogView,
    ) -> Result<EffectiveMcpPolicy, ApplicationError> {
        intersect_mcp_policy_with_catalog(request, policy, catalog)
    }

    /// Checks `.prompt2aws/mcp-policy.yaml` via `WorkspaceFileReadPort` and updates `previous`
    /// with fail-closed sticky semantics:
    /// - Missing file stays `Absent` ONLY when no policy was ever loaded (`!ever_loaded_policy`);
    ///   removing a previously loaded policy locks into `FailedClosed` (`POLICY_DELETED_FAIL_CLOSED`).
    /// - Any I/O error, symlink rejection, YAML corruption, or empty intersection locks into
    ///   `failed_closed = true` with `EffectiveMcpPolicy::fail_closed_empty()` until valid policy recovers.
    pub fn refresh_sticky_policy(
        &self,
        files: &dyn WorkspaceFileReadPort,
        request: &McpPolicyRequest,
        catalog: &ToolCatalogView,
        previous: Option<&StickyPolicySnapshot>,
    ) -> StickyPolicySnapshot {
        self.refresh_sticky_policy_optional_catalog(files, request, Some(catalog), previous)
    }

    /// Variant of [`Self::refresh_sticky_policy`] allowing `catalog = None` when MCP toolsets are
    /// disabled (e.g. `prompt2aws-server` built without `mcp-http`), while still validating policy
    /// YAML syntax, governance budgets/waivers, and sticky fail-closed tamper semantics.
    pub fn refresh_sticky_policy_optional_catalog(
        &self,
        files: &dyn WorkspaceFileReadPort,
        request: &McpPolicyRequest,
        catalog: Option<&ToolCatalogView>,
        previous: Option<&StickyPolicySnapshot>,
    ) -> StickyPolicySnapshot {
        let prev_ever_loaded =
            previous.is_some_and(|p| p.ever_loaded_policy || p.last_sha256.is_some());
        let prev_failed = previous.is_some_and(|p| p.failed_closed);
        let prev_sha = previous.and_then(|p| p.last_sha256);

        match files.read_bounded_rel_file(WORKSPACE_POLICY_REL_PATH, MAX_WORKSPACE_POLICY_BYTES) {
            Err(err) if err.category == PortErrorCategory::NotFound => {
                if prev_ever_loaded || prev_failed {
                    return StickyPolicySnapshot {
                        status: StickyPolicyStatus::FailedClosed,
                        policy_spec: None,
                        effective_policy: EffectiveMcpPolicy::fail_closed_empty(),
                        last_sha256: None,
                        ever_loaded_policy: true,
                        failed_closed: true,
                        failure_code: Some("POLICY_DELETED_FAIL_CLOSED"),
                        failure_reason: Some(
                            "workspace policy file was removed after load; failing closed instead of reverting to permissive defaults"
                                .to_string(),
                        ),
                    };
                }
                if previous.is_some_and(|p| !p.failed_closed && !p.ever_loaded_policy) {
                    let mut unchanged = previous.cloned().unwrap_or_default();
                    unchanged.status = StickyPolicyStatus::Unchanged;
                    return unchanged;
                }
                let eff_res = match catalog {
                    Some(cat) => self.evaluate_tools(request, None, cat),
                    None => Ok(EffectiveMcpPolicy::fail_closed_empty()),
                };
                match eff_res {
                    Ok(eff) => StickyPolicySnapshot {
                        status: StickyPolicyStatus::Absent,
                        policy_spec: None,
                        effective_policy: eff,
                        last_sha256: None,
                        ever_loaded_policy: false,
                        failed_closed: false,
                        failure_code: None,
                        failure_reason: None,
                    },
                    Err(eval_err) => StickyPolicySnapshot {
                        status: StickyPolicyStatus::FailedClosed,
                        policy_spec: None,
                        effective_policy: EffectiveMcpPolicy::fail_closed_empty(),
                        last_sha256: None,
                        ever_loaded_policy: false,
                        failed_closed: true,
                        failure_code: Some(map_policy_err_code(&eval_err)),
                        failure_reason: Some(eval_err.to_string()),
                    },
                }
            }
            Err(err) => {
                let code = match err.category {
                    PortErrorCategory::PolicyDenied => "POLICY_PATH_REJECTED",
                    PortErrorCategory::SizeLimit => "POLICY_FILE_TOO_LARGE",
                    _ => "POLICY_READ_FAILED",
                };
                StickyPolicySnapshot {
                    status: StickyPolicyStatus::FailedClosed,
                    policy_spec: None,
                    effective_policy: EffectiveMcpPolicy::fail_closed_empty(),
                    last_sha256: prev_sha,
                    ever_loaded_policy: true,
                    failed_closed: true,
                    failure_code: Some(code),
                    failure_reason: Some(err.to_string()),
                }
            }
            Ok(raw) => {
                let digest: [u8; 32] = Sha256::digest(raw.as_bytes()).into();
                if let Some(prev) = previous {
                    if prev.last_sha256 == Some(digest) && !prev.failed_closed {
                        let mut unchanged = prev.clone();
                        unchanged.status = StickyPolicyStatus::Unchanged;
                        return unchanged;
                    }
                }
                let parsed =
                    WorkspacePolicySpec::parse_yaml_with_catalog(&raw, catalog).and_then(|spec| {
                        let eff = match catalog {
                            Some(cat) => self.evaluate_tools(request, Some(&spec), cat)?,
                            None => EffectiveMcpPolicy::fail_closed_empty(),
                        };
                        Ok((spec, eff))
                    });
                match parsed {
                    Ok((spec, eff)) => StickyPolicySnapshot {
                        status: StickyPolicyStatus::Active,
                        policy_spec: Some(spec),
                        effective_policy: eff,
                        last_sha256: Some(digest),
                        ever_loaded_policy: true,
                        failed_closed: false,
                        failure_code: None,
                        failure_reason: None,
                    },
                    Err(err) => StickyPolicySnapshot {
                        status: StickyPolicyStatus::FailedClosed,
                        policy_spec: None,
                        effective_policy: EffectiveMcpPolicy::fail_closed_empty(),
                        last_sha256: Some(digest),
                        ever_loaded_policy: true,
                        failed_closed: true,
                        failure_code: Some(map_policy_err_code(&err)),
                        failure_reason: Some(err.to_string()),
                    },
                }
            }
        }
    }

    /// Computes effective `governance.fail_on` ceiling rejecting CLI relaxation below workspace policy.
    pub fn evaluate_governance_fail_on(
        &self,
        cli_explicit: Option<GovernanceFailOn>,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<GovernanceFailOn, ApplicationError> {
        let policy_min = policy.and_then(|p| p.governance.fail_on);
        enforce_governance_fail_on(cli_explicit, policy_min)
    }

    /// Returns `true` if any open finding in `bundle` meets or exceeds `threshold`.
    pub fn bundle_fails_threshold(
        &self,
        bundle: &crate::governance_service::ArchitectureReviewBundle,
        threshold: GovernanceFailOn,
    ) -> bool {
        threshold.bundle_fails_threshold(bundle)
    }
}

fn map_policy_err_code(err: &ApplicationError) -> &'static str {
    match err.error_code() {
        "POLICY_INTERSECTION_EMPTY" => "POLICY_INTERSECTION_EMPTY",
        "POLICY_PROFILE_DENIED" => "POLICY_PROFILE_DENIED",
        "INVALID_POLICY_BUDGET" => "INVALID_POLICY_BUDGET",
        "POLICY_FILE_TOO_LARGE" => "POLICY_FILE_TOO_LARGE",
        "POLICY_PATH_REJECTED" | "PATH_TRAVERSAL_BLOCKED" => "POLICY_PATH_REJECTED",
        _ => "INVALID_POLICY_FORMAT",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use p2a_ports::PortError;

    use super::super::catalog::ToolCapabilityDescriptor;
    use super::*;

    struct MemFiles {
        files: BTreeMap<String, Result<String, PortError>>,
    }

    impl WorkspaceFileReadPort for MemFiles {
        fn read_bounded_rel_file(
            &self,
            rel_path: &str,
            max_bytes: usize,
        ) -> Result<String, PortError> {
            match self.files.get(rel_path) {
                Some(Ok(s)) if s.len() <= max_bytes => Ok(s.clone()),
                Some(Ok(_)) => Err(PortError::not_configured("too large")),
                Some(Err(e)) => Err(e.clone()),
                None => Err(PortError::not_found("missing")),
            }
        }

        fn exists_no_symlink(&self, rel_path: &str) -> Result<bool, PortError> {
            Ok(matches!(self.files.get(rel_path), Some(Ok(_))))
        }
    }

    fn custom_catalog() -> ToolCatalogView {
        ToolCatalogView::new(
            ["read", "write"],
            ["full", "readonly"],
            "full",
            vec![
                ToolCapabilityDescriptor {
                    name: "inspect_doc".to_string(),
                    toolsets: BTreeSet::from(["read".to_string()]),
                    profiles: BTreeSet::from(["readonly".to_string()]),
                    mutates_workspace_or_db: false,
                },
                ToolCapabilityDescriptor {
                    name: "mutate_doc".to_string(),
                    toolsets: BTreeSet::from(["write".to_string()]),
                    profiles: BTreeSet::new(),
                    mutates_workspace_or_db: true,
                },
            ],
        )
    }

    #[test]
    fn sticky_policy_tracks_tamper_corruption_fail_closed_and_recovery() {
        let svc = WorkspacePolicyService::new();
        let catalog = custom_catalog();
        let req = McpPolicyRequest {
            read_only: false,
            profile: "full".to_string(),
            toolsets: BTreeSet::from(["read".to_string(), "write".to_string()]),
            denied_tools: BTreeSet::new(),
        };

        let absent = svc.refresh_sticky_policy(
            &MemFiles {
                files: BTreeMap::new(),
            },
            &req,
            &catalog,
            None,
        );
        assert_eq!(absent.status, StickyPolicyStatus::Absent);
        assert!(absent.effective_policy.is_tool_callable("mutate_doc"));

        // Corrupt policy -> fails closed.
        let mut bad_files = BTreeMap::new();
        bad_files.insert(
            WORKSPACE_POLICY_REL_PATH.to_string(),
            Ok("schema_version: 99\n".to_string()),
        );
        let failed = svc.refresh_sticky_policy(
            &MemFiles { files: bad_files },
            &req,
            &catalog,
            Some(&absent),
        );
        assert_eq!(failed.status, StickyPolicyStatus::FailedClosed);
        assert!(failed.failed_closed);
        assert!(!failed.effective_policy.allow_mutations);
        assert!(failed.effective_policy.effective_tools.is_empty());

        // Valid policy -> recovers cleanly & enforces mutating guard from injected catalog.
        let mut good_files = BTreeMap::new();
        good_files.insert(
            WORKSPACE_POLICY_REL_PATH.to_string(),
            Ok("schema_version: 1\nmcp:\n  enforce_read_only: true\n".to_string()),
        );
        let recovered = svc.refresh_sticky_policy(
            &MemFiles {
                files: good_files.clone(),
            },
            &req,
            &catalog,
            Some(&failed),
        );
        assert_eq!(recovered.status, StickyPolicyStatus::Active);
        assert!(!recovered.failed_closed);
        assert!(recovered.effective_policy.is_tool_callable("inspect_doc"));
        assert!(!recovered.effective_policy.is_tool_callable("mutate_doc"));

        // Deleting previously loaded policy file MUST remain sticky fail-closed!
        let deleted = svc.refresh_sticky_policy_optional_catalog(
            &MemFiles {
                files: BTreeMap::new(),
            },
            &req,
            None,
            Some(&recovered),
        );
        assert_eq!(deleted.status, StickyPolicyStatus::FailedClosed);
        assert!(deleted.failed_closed);
        assert_eq!(deleted.failure_code, Some("POLICY_DELETED_FAIL_CLOSED"));
    }
}

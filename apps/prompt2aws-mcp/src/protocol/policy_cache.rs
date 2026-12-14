//! Bounded `(mtime, len, sha256)` fail-closed `.prompt2aws/mcp-policy.yaml` hot-reload cache (`M-P1-3`).

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;
use std::time::SystemTime;

use p2a_application::{
    EffectiveMcpPolicy, WorkspacePolicySpec, MAX_WORKSPACE_POLICY_BYTES, WORKSPACE_POLICY_REL_PATH,
};
use sha2::{Digest, Sha256};

use crate::protocol::policy_loader::{
    canonical_workspace_root, compute_effective_mcp_policy, fail_closed_empty_policy,
    is_reparse_or_symlink,
};
use crate::protocol::McpSharedState;

#[derive(Debug, Clone)]
pub(crate) struct PolicyCacheState {
    pub(crate) last_meta: Option<(Option<SystemTime>, u64, [u8; 32])>,
    pub(crate) last_stat: Option<(SystemTime, u64)>,
    pub(crate) ever_loaded_disk_policy: bool,
    pub(crate) failed_closed: bool,
    pub(crate) failure_code: Option<&'static str>,
    pub(crate) policy_status: &'static str,
}

impl Default for PolicyCacheState {
    fn default() -> Self {
        Self {
            last_meta: None,
            last_stat: None,
            ever_loaded_disk_policy: false,
            failed_closed: false,
            failure_code: None,
            policy_status: "unconfigured",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PolicyDiagnosticsSnapshot {
    pub(crate) policy_status: &'static str,
    pub(crate) failure_code: Option<&'static str>,
    pub(crate) failed_closed: bool,
    pub(crate) ever_loaded_disk_policy: bool,
}

enum DiskPolicyProbe {
    Absent,
    UnchangedStat,
    ReadBytes {
        mtime: Option<SystemTime>,
        len: u64,
        sha256: [u8; 32],
        raw: String,
    },
    FailedClosed(&'static str),
}

impl McpSharedState {
    pub(crate) fn record_initial_policy_load(
        &self,
        workspace_root: Option<&Path>,
        loaded_from_disk: bool,
        failed_code: Option<&'static str>,
    ) {
        let Ok(mut cache) = self.policy_cache.lock() else {
            return;
        };
        if let Some(code) = failed_code {
            cache.ever_loaded_disk_policy = true;
            cache.failed_closed = true;
            cache.failure_code = Some(code);
            cache.policy_status = "failed_closed";
            return;
        }
        if loaded_from_disk {
            cache.ever_loaded_disk_policy = true;
            cache.failed_closed = false;
            cache.failure_code = None;
            cache.policy_status = "active";
            if let Some(root) = workspace_root {
                if let DiskPolicyProbe::ReadBytes {
                    mtime, len, sha256, ..
                } = probe_disk_policy(root, None)
                {
                    cache.last_stat = mtime.map(|m| (m, len));
                    cache.last_meta = Some((mtime, len, sha256));
                }
            }
        } else if self
            .control
            .lock()
            .is_ok_and(|c| c.workspace_policy.is_some())
        {
            cache.policy_status = "inline_override";
            cache.failed_closed = false;
            cache.failure_code = None;
        }
    }

    pub(crate) fn policy_diagnostics(&self) -> PolicyDiagnosticsSnapshot {
        self.policy_cache
            .lock()
            .map(|c| PolicyDiagnosticsSnapshot {
                policy_status: c.policy_status,
                failure_code: c.failure_code,
                failed_closed: c.failed_closed,
                ever_loaded_disk_policy: c.ever_loaded_disk_policy,
            })
            .unwrap_or(PolicyDiagnosticsSnapshot {
                policy_status: "failed_closed",
                failure_code: Some("POLICY_LOCK_ERROR"),
                failed_closed: true,
                ever_loaded_disk_policy: true,
            })
    }

    /// Refreshes `.prompt2aws/mcp-policy.yaml` fail-closed using bounded `(mtime, len, sha256)` cache.
    /// Returns `true` if effective visibility (`effective_tools` or `allow_mutations`) changed.
    pub(crate) fn refresh_workspace_policy(&self) -> bool {
        let root_opt = self.workspace_root.lock().ok().and_then(|g| g.clone());
        let Some(root) = root_opt else {
            return false;
        };

        let (prev_stat, prev_sha, ever_loaded, was_failed) = match self.policy_cache.lock() {
            Ok(c) => (
                c.last_stat,
                c.last_meta.as_ref().map(|m| m.2),
                c.ever_loaded_disk_policy,
                c.failed_closed,
            ),
            Err(_) => return false,
        };

        let probe = probe_disk_policy(&root, prev_stat);
        let visibility_changed = match probe {
            DiskPolicyProbe::UnchangedStat => false,
            DiskPolicyProbe::Absent => {
                if ever_loaded || was_failed {
                    self.apply_policy_transition(
                        None,
                        fail_closed_empty_policy(),
                        true,
                        Some("POLICY_DELETED_FAIL_CLOSED"),
                        "failed_closed",
                        None,
                        None,
                        true,
                    )
                } else {
                    false
                }
            }
            DiskPolicyProbe::FailedClosed(code) => self.apply_policy_transition(
                None,
                fail_closed_empty_policy(),
                true,
                Some(code),
                "failed_closed",
                None,
                None,
                true,
            ),
            DiskPolicyProbe::ReadBytes {
                mtime,
                len,
                sha256,
                raw,
            } => {
                if prev_sha == Some(sha256) && !was_failed {
                    if let Ok(mut cache) = self.policy_cache.lock() {
                        cache.last_stat = mtime.map(|m| (m, len));
                        cache.last_meta = Some((mtime, len, sha256));
                    }
                    false
                } else {
                    let startup = self.control.lock().ok().map(|c| {
                        (
                            c.startup_read_only,
                            c.tool_profile,
                            c.enabled_toolsets.clone(),
                        )
                    });
                    let Some((ro, profile, toolsets)) = startup else {
                        return false;
                    };
                    match WorkspacePolicySpec::parse_yaml(&raw).and_then(|spec| {
                        compute_effective_mcp_policy(ro, profile, &toolsets, Some(&spec))
                            .map(|eff| (spec, eff))
                    }) {
                        Ok((spec, eff)) => self.apply_policy_transition(
                            Some(spec),
                            eff,
                            false,
                            None,
                            "active",
                            mtime.map(|m| (m, len)),
                            Some((mtime, len, sha256)),
                            true,
                        ),
                        Err(err) => self.apply_policy_transition(
                            None,
                            fail_closed_empty_policy(),
                            true,
                            Some(map_policy_parse_err_code(&err)),
                            "failed_closed",
                            mtime.map(|m| (m, len)),
                            Some((mtime, len, sha256)),
                            true,
                        ),
                    }
                }
            }
        };

        if visibility_changed {
            self.subscriptions.notify_tools_list_changed();
            let diag = self.policy_diagnostics();
            let level = if diag.failed_closed {
                crate::protocol::logging::McpLogLevel::Warning
            } else {
                crate::protocol::logging::McpLogLevel::Notice
            };
            crate::protocol::logging::emit_stdio_log(
                self,
                level,
                "policy",
                serde_json::json!({
                    "event": "workspace_policy_changed",
                    "policy_status": diag.policy_status,
                    "failed_closed": diag.failed_closed,
                }),
            );
        }
        visibility_changed
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_policy_transition(
        &self,
        new_spec: Option<WorkspacePolicySpec>,
        new_eff: EffectiveMcpPolicy,
        failed_closed: bool,
        failure_code: Option<&'static str>,
        policy_status: &'static str,
        new_stat: Option<(SystemTime, u64)>,
        new_meta: Option<(Option<SystemTime>, u64, [u8; 32])>,
        mark_ever_loaded: bool,
    ) -> bool {
        let changed = if let Ok(mut ctrl) = self.control.lock() {
            let vis_changed = ctrl.effective_policy.effective_tools != new_eff.effective_tools
                || ctrl.effective_policy.allow_mutations != new_eff.allow_mutations
                || ctrl.effective_policy.read_only != new_eff.read_only;
            ctrl.workspace_policy = new_spec;
            ctrl.effective_policy = new_eff;
            ctrl.read_only = ctrl.effective_policy.read_only;
            vis_changed
        } else {
            false
        };
        if let Ok(mut cache) = self.policy_cache.lock() {
            if mark_ever_loaded {
                cache.ever_loaded_disk_policy = true;
            }
            cache.failed_closed = failed_closed;
            cache.failure_code = failure_code;
            cache.policy_status = policy_status;
            cache.last_stat = new_stat;
            cache.last_meta = new_meta;
        }
        changed
    }
}

fn probe_disk_policy(root: &Path, prev_stat: Option<(SystemTime, u64)>) -> DiskPolicyProbe {
    let Ok(Some(canon_root)) = canonical_workspace_root(root) else {
        return DiskPolicyProbe::Absent;
    };
    let mut cursor = canon_root.clone();
    for seg in WORKSPACE_POLICY_REL_PATH.split('/') {
        cursor.push(seg);
        let meta = match fs::symlink_metadata(&cursor) {
            Ok(m) => m,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return DiskPolicyProbe::Absent,
            Err(_) => return DiskPolicyProbe::FailedClosed("POLICY_PATH_REJECTED"),
        };
        if is_reparse_or_symlink(&meta) {
            return DiskPolicyProbe::FailedClosed("POLICY_PATH_REJECTED");
        }
    }
    let final_meta = match fs::symlink_metadata(&cursor) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return DiskPolicyProbe::Absent,
        Err(_) => return DiskPolicyProbe::FailedClosed("POLICY_PATH_REJECTED"),
    };
    if is_reparse_or_symlink(&final_meta) || !final_meta.is_file() {
        return DiskPolicyProbe::FailedClosed("POLICY_PATH_REJECTED");
    }
    let Ok(canon_file) = fs::canonicalize(&cursor) else {
        return DiskPolicyProbe::FailedClosed("POLICY_PATH_REJECTED");
    };
    if !canon_file.starts_with(&canon_root) {
        return DiskPolicyProbe::FailedClosed("PATH_TRAVERSAL_BLOCKED");
    }

    let len = final_meta.len();
    if len > MAX_WORKSPACE_POLICY_BYTES as u64 {
        return DiskPolicyProbe::FailedClosed("POLICY_FILE_TOO_LARGE");
    }
    let mtime = final_meta.modified().ok();
    if let (Some(m), Some((pm, plen))) = (mtime, prev_stat) {
        if m == pm && len == plen {
            return DiskPolicyProbe::UnchangedStat;
        }
    }

    let Ok(file) = File::open(&canon_file) else {
        return DiskPolicyProbe::FailedClosed("POLICY_READ_FAILED");
    };
    let Ok(fd_meta) = file.metadata() else {
        return DiskPolicyProbe::FailedClosed("POLICY_READ_FAILED");
    };
    if is_reparse_or_symlink(&fd_meta) || !fd_meta.is_file() {
        return DiskPolicyProbe::FailedClosed("POLICY_PATH_REJECTED");
    }
    if fd_meta.len() > MAX_WORKSPACE_POLICY_BYTES as u64 {
        return DiskPolicyProbe::FailedClosed("POLICY_FILE_TOO_LARGE");
    }
    let mut buf = Vec::new();
    if file
        .take((MAX_WORKSPACE_POLICY_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .is_err()
    {
        return DiskPolicyProbe::FailedClosed("POLICY_READ_FAILED");
    }
    if buf.len() > MAX_WORKSPACE_POLICY_BYTES {
        return DiskPolicyProbe::FailedClosed("POLICY_FILE_TOO_LARGE");
    }
    let mut hasher = Sha256::new();
    hasher.update(&buf);
    let sha256: [u8; 32] = hasher.finalize().into();
    let Ok(raw) = String::from_utf8(buf) else {
        return DiskPolicyProbe::FailedClosed("INVALID_POLICY_FORMAT");
    };
    DiskPolicyProbe::ReadBytes {
        mtime,
        len: fd_meta.len(),
        sha256,
        raw,
    }
}

fn map_policy_parse_err_code(err: &p2a_application::ApplicationError) -> &'static str {
    match err.error_code() {
        "POLICY_INTERSECTION_EMPTY" => "POLICY_INTERSECTION_EMPTY",
        "POLICY_PROFILE_DENIED" => "POLICY_PROFILE_DENIED",
        "INVALID_POLICY_BUDGET" => "INVALID_POLICY_BUDGET",
        "POLICY_FILE_TOO_LARGE" => "POLICY_FILE_TOO_LARGE",
        "POLICY_PATH_REJECTED" | "PATH_TRAVERSAL_BLOCKED" => "POLICY_PATH_REJECTED",
        _ => "INVALID_POLICY_FORMAT",
    }
}

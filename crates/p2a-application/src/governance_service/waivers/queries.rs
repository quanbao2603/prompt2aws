//! Read-only workspace waiver loading, configuration discovery, and revision/expiry evaluation (`S2-7`).

use p2a_ports::PortErrorCategory;
use p2a_well_architected::PolicyWaiver;

use super::models::{record_to_waiver, WaiverEvaluationOutcome, WorkspaceWaiverSnapshot};
use super::rules::{
    parse_trusted_waivers_str, resolve_configured_waivers_rel_path, resolve_target_rel_path,
    select_waivers_for_document, validate_and_redact_waivers,
};
use super::service::WaiverService;
use crate::ApplicationError;

impl WaiverService {
    /// Resolves ONLY explicitly configured `governance.default_waivers_file` from workspace policy.
    pub fn resolve_configured_waivers_rel_path(&self) -> Result<Option<String>, ApplicationError> {
        resolve_configured_waivers_rel_path(self.files.as_ref())
    }

    /// Resolves effective waivers file path honoring explicit path -> workspace policy default -> standard path.
    pub fn resolve_waivers_rel_path(
        &self,
        explicit_rel_path: Option<&str>,
    ) -> Result<String, ApplicationError> {
        self.resolve_target_rel_path(explicit_rel_path, false)
    }

    pub(super) fn resolve_target_rel_path(
        &self,
        explicit_rel_path: Option<&str>,
        require_configured: bool,
    ) -> Result<String, ApplicationError> {
        resolve_target_rel_path(self.files.as_ref(), explicit_rel_path, require_configured)
    }

    fn load_from_rel_path(
        &self,
        rel_path: &str,
    ) -> Result<(bool, Vec<PolicyWaiver>), ApplicationError> {
        if let Some(ref store) = self.waiver_store {
            let (exists, records) = store.load_waivers(rel_path)?;
            let mapped = records.into_iter().map(record_to_waiver).collect();
            return Ok((exists, validate_and_redact_waivers(mapped)?));
        }
        if let Some(ref files) = self.files {
            match files.read_bounded_rel_file(rel_path, super::MAX_WAIVERS_FILE_BYTES) {
                Ok(raw) => return Ok((true, parse_trusted_waivers_str(&raw)?)),
                Err(err) if err.category == PortErrorCategory::NotFound => {
                    return Ok((false, Vec::new()));
                }
                Err(err) => return Err(ApplicationError::Port(err)),
            }
        }
        Ok((false, Vec::new()))
    }

    /// Loads workspace waivers, returning `configured: false` if `default_waivers_file` is unset.
    pub fn load_configured_snapshot(&self) -> Result<WorkspaceWaiverSnapshot, ApplicationError> {
        let Some(rel_path) = self.resolve_configured_waivers_rel_path()? else {
            return Ok(WorkspaceWaiverSnapshot {
                configured: false,
                default_waivers_file: None,
                file_exists: false,
                waivers: Vec::new(),
            });
        };
        let (file_exists, waivers) = self.load_from_rel_path(&rel_path)?;
        Ok(WorkspaceWaiverSnapshot {
            configured: true,
            default_waivers_file: Some(rel_path),
            file_exists,
            waivers,
        })
    }

    /// Loads and validates waivers from workspace storage (`WorkspaceWaiverPort` or `WorkspaceFileReadPort`).
    pub fn load_from_workspace(
        &self,
        explicit_rel_path: Option<&str>,
    ) -> Result<(bool, Vec<PolicyWaiver>), ApplicationError> {
        let rel_path = self.resolve_waivers_rel_path(explicit_rel_path)?;
        self.load_from_rel_path(&rel_path)
    }

    /// Selects waivers strictly from configured `governance.default_waivers_file` for `doc_revision`.
    pub fn select_configured_for_document(
        &self,
        doc_revision: u64,
        requested_ids: Option<&[String]>,
        enforce_source_revision: bool,
        require_file_if_configured: bool,
    ) -> Result<Vec<PolicyWaiver>, ApplicationError> {
        let snap = self.load_configured_snapshot()?;
        if !snap.configured {
            if requested_ids.is_some_and(|ids| !ids.is_empty()) {
                return Err(ApplicationError::InvalidInput {
                    code: "WAIVERS_NOT_CONFIGURED",
                    message: "waiver_ids requested, but workspace .prompt2aws/mcp-policy.yaml governance.default_waivers_file is not configured".to_string(),
                });
            }
            return Ok(Vec::new());
        }
        if require_file_if_configured && !snap.file_exists {
            let rel = snap.default_waivers_file.as_deref().unwrap_or("");
            return Err(ApplicationError::NotFound {
                code: "WAIVERS_FILE_NOT_FOUND",
                message: format!("configured governance.default_waivers_file '{rel}' not found"),
            });
        }
        select_waivers_for_document(
            snap.waivers,
            doc_revision,
            requested_ids,
            enforce_source_revision,
        )
    }

    /// Evaluates loaded workspace waivers against `doc_revision`, requested IDs, and wall-clock expiry.
    pub fn evaluate_for_document(
        &self,
        explicit_rel_path: Option<&str>,
        doc_revision: u64,
        requested_ids: Option<&[String]>,
        enforce_source_revision: bool,
        now_epoch_secs: u64,
    ) -> Result<WaiverEvaluationOutcome, ApplicationError> {
        let (_exists, trusted) = self.load_from_workspace(explicit_rel_path)?;
        let selected = select_waivers_for_document(
            trusted,
            doc_revision,
            requested_ids,
            enforce_source_revision,
        )?;
        let (mut active, mut expired) = (Vec::new(), Vec::new());
        for w in selected {
            if now_epoch_secs >= w.expires_at_epoch_secs {
                expired.push(w);
            } else {
                active.push(w);
            }
        }
        Ok(WaiverEvaluationOutcome { active, expired })
    }
}

//! Compile-time read/compute and read-only workspace access traits and macros for CLI runtimes.
//!
//! Intentionally free of `p2a_infrastructure` imports so `composition.rs` remains the sole
//! composition root allowlisted by Architecture Gate 2.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_application::{
    AppServices, ApplicationError, McpProposalPreviewBundle, ProposalInspectionSummary,
    VersionDiffBundle, WorkspaceChangeWatchService,
};
use p2a_ports::{
    AuditEventRecord, DocumentHistoryState, DocumentSummary, DocumentVersionSummary,
    ProposalQueryFilter, WorkspaceIacFileEntry,
};
use p2a_schema::ArchitectureDocument;

use crate::cli_types::CliFailure;
use crate::composition_opts::CliDbState;
pub use crate::composition_read_services::CliReadServices;

/// Base read/compute capabilities implemented by ALL typed CLI runtimes.
pub trait CliReadAccess {
    fn catalog_origin(&self) -> &str;
    fn is_quiet(&self) -> bool;
    fn workspace_dir(&self) -> &Path;
    fn canonical_workspace_dir(&self) -> Result<PathBuf, CliFailure>;
    fn read_workspace_rel_bounded(
        &self,
        rel_path: &str,
        max_bytes: usize,
        label: &str,
    ) -> Result<Option<String>, CliFailure>;
    fn read_first_user_config_bounded(
        &self,
        max_bytes: usize,
    ) -> Result<Option<(PathBuf, String)>, CliFailure>;
    fn preflight_output_file(&self, target: &Path) -> Result<PathBuf, CliFailure>;
    fn preflight_output_dir(&self, target: &Path) -> Result<PathBuf, CliFailure>;
    fn read_services(&self) -> CliReadServices<'_>;
}

macro_rules! impl_cli_read_access {
    ($($ty:ty),+ ; $services:ident, $meta:ident) => {
        $(
            impl $crate::composition_access::CliReadAccess for $ty {
                fn catalog_origin(&self) -> &str {
                    &self.$meta.catalog_origin
                }
                fn is_quiet(&self) -> bool {
                    self.$meta.quiet
                }
                fn workspace_dir(&self) -> &std::path::Path {
                    &self.$meta.workspace_dir
                }
                fn canonical_workspace_dir(
                    &self,
                ) -> Result<std::path::PathBuf, $crate::cli_types::CliFailure> {
                    self.$meta.canonical_workspace_dir()
                }
                fn read_workspace_rel_bounded(
                    &self,
                    rel_path: &str,
                    max_bytes: usize,
                    label: &str,
                ) -> Result<Option<String>, $crate::cli_types::CliFailure> {
                    $crate::composition_read_services::CliReadServices::new(&self.$services)
                        .read_workspace_rel_bounded(rel_path, max_bytes, label)
                }
                fn read_first_user_config_bounded(
                    &self,
                    max_bytes: usize,
                ) -> Result<Option<(std::path::PathBuf, String)>, $crate::cli_types::CliFailure> {
                    self.$meta.read_first_user_config_bounded(max_bytes)
                }
                fn preflight_output_file(
                    &self,
                    target: &std::path::Path,
                ) -> Result<std::path::PathBuf, $crate::cli_types::CliFailure> {
                    self.$meta.preflight_output_file(target)
                }
                fn preflight_output_dir(
                    &self,
                    target: &std::path::Path,
                ) -> Result<std::path::PathBuf, $crate::cli_types::CliFailure> {
                    self.$meta.preflight_output_dir(target)
                }
                fn read_services(&self) -> $crate::composition_access::CliReadServices<'_> {
                    $crate::composition_read_services::CliReadServices::new(&self.$services)
                }
            }
        )+
    };
}

pub(crate) use impl_cli_read_access;

/// Read-only workspace SQLite, proposal, and credential-readiness facade exposed ONLY by
/// [`crate::composition::ReadOnlyCliRuntime`] and [`crate::composition::WritableCliRuntime`].
#[derive(Clone, Copy)]
pub struct CliWorkspaceReadServices<'a>(&'a Arc<AppServices>);

impl<'a> CliWorkspaceReadServices<'a> {
    pub(crate) fn new(services: &'a Arc<AppServices>) -> Self {
        Self(services)
    }

    pub fn open_document(
        &self,
        id: &str,
    ) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        self.0.document_queries().get_document(id)
    }

    pub fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        self.0.document_queries().list_documents()
    }

    pub fn list_versions(
        &self,
        document_id: &str,
    ) -> Result<Vec<DocumentVersionSummary>, ApplicationError> {
        self.0.version_history().list_versions(document_id)
    }

    pub fn diff_version_against_live(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<VersionDiffBundle, ApplicationError> {
        self.0
            .version_history()
            .get_version_diff(document_id, version_id)
    }

    pub fn get_history_state(
        &self,
        document_id: &str,
    ) -> Result<DocumentHistoryState, ApplicationError> {
        self.0.version_history().get_history_state(document_id)
    }

    pub fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        self.0
            .workspace_policy()
            .list_audit_events(document_id, limit)
    }

    pub fn list_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
        now_epoch_secs: u64,
    ) -> Result<(Vec<ProposalInspectionSummary>, Option<String>), ApplicationError> {
        self.0
            .proposal_workflow()
            .list_proposals_paged(filter, now_epoch_secs)
    }

    pub fn get_proposal_summary(
        &self,
        run_id: &str,
        document_id: Option<&str>,
        now_epoch_secs: u64,
    ) -> Result<ProposalInspectionSummary, ApplicationError> {
        self.0
            .proposal_workflow()
            .get_proposal_summary(run_id, document_id, now_epoch_secs)
    }

    pub fn preview_mcp_proposal_workspace(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        self.0.proposal_workflow().preview_mcp_proposal_workspace(
            document_id,
            proposal_id,
            now_epoch_secs,
        )
    }

    pub fn list_workspace_iac_files(&self) -> Result<Vec<WorkspaceIacFileEntry>, ApplicationError> {
        self.0.governance_drift().list_workspace_iac_files()
    }

    pub fn watch_service(&self) -> Option<WorkspaceChangeWatchService> {
        self.0.document_queries().watch_service()
    }

    pub fn auth_status(&self) -> Vec<(&'static str, bool)> {
        self.0.auth_model().auth_status()
    }

    pub fn byok_status(&self) -> p2a_application::ByokStatus {
        self.0.auth_model().byok_status()
    }

    pub fn list_model_profiles(
        &self,
    ) -> Result<Vec<p2a_ports::SessionModelProfile>, ApplicationError> {
        self.0.auth_model().list_profiles()
    }

    pub fn get_model_profile(
        &self,
        id: &str,
    ) -> Result<Option<p2a_ports::SessionModelProfile>, ApplicationError> {
        self.0.auth_model().get_profile(id)
    }

    pub fn resolve_provider_for_request(
        &self,
        req: p2a_application::ResolveAiProviderRequest,
    ) -> Result<p2a_application::ResolvedAiProvider, ApplicationError> {
        self.0.auth_model().resolve_provider_for_request(req)
    }

    pub async fn probe_provider(
        &self,
        req: p2a_application::ProbeModelRequest,
        cancel: &dyn p2a_ports::CancellationCheck,
    ) -> Result<p2a_ports::AiProbeResponse, ApplicationError> {
        self.0.auth_model().probe_provider(req, cancel).await
    }
}

/// Workspace database & credential-readiness access implemented ONLY by
/// [`crate::composition::ReadOnlyCliRuntime`] and [`crate::composition::WritableCliRuntime`].
pub trait CliWorkspaceReadAccess: CliReadAccess {
    fn db_state(&self) -> &CliDbState;
    fn is_db_ready(&self) -> bool {
        matches!(self.db_state(), CliDbState::Ready { .. })
    }
    fn db_path(&self) -> &Path;
    fn workspace_read_services(&self) -> CliWorkspaceReadServices<'_>;
}

macro_rules! impl_cli_workspace_read_access {
    ($($ty:ty),+ ; $services:ident, $db:ident) => {
        $(
            impl $crate::composition_access::CliWorkspaceReadAccess for $ty {
                fn db_state(&self) -> &$crate::composition_opts::CliDbState {
                    &self.$db.db_state
                }
                fn db_path(&self) -> &std::path::Path {
                    &self.$db.db_path
                }
                fn workspace_read_services(
                    &self,
                ) -> $crate::composition_access::CliWorkspaceReadServices<'_> {
                    $crate::composition_access::CliWorkspaceReadServices::new(&self.$services)
                }
            }
        )+
    };
}

pub(crate) use impl_cli_workspace_read_access;

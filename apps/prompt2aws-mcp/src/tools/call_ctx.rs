//! Ultra-thin per-invocation tool contexts exposing ONLY narrow facades & subsystem slices (`S4-2`).

use p2a_ai::AiProgressSink;
use p2a_application::{
    AiArchitectFacade, AuthModelFacade, CloudPricingFacade, DocumentCommands, DocumentQueries,
    GovernanceDriftFacade, ProposalWorkflowFacade, RenderExportFacade, VersionHistoryFacade,
};
use p2a_ports::CancellationCheck;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::handlers::ai_generate::GenerateArchitecturePreviewDeps;
use crate::handlers::ai_proposals::{
    CommitProposalDeps, ProposalPersistenceDeps, ProposeTopologyPatchDeps,
};
use crate::handlers::ai_workbench::ProposeAiEditDeps;
use crate::handlers::analysis::ArchitectureReviewDeps;
use crate::handlers::analysis_proposal::GovernanceProposalDeps;
use crate::handlers::discovery::DiscoverPreviewDeps;
use crate::handlers::export_bundle::ExportArchitectureDeps;
use crate::handlers::iac_sim::IacImportPreviewDeps;
use crate::handlers::import_preview::ImportPreviewDeps;
use crate::handlers::pages::ProposePageChangeDeps;
use crate::handlers::proposals::RequestDeleteDocumentDeps;
use crate::handlers::versions::RequestRestoreVersionDeps;
use crate::protocol::era::ProtocolEra;
use crate::protocol::rpc_framing::ToolExecError;
use crate::protocol::tool_router_sync::parse_tool_args;
use crate::protocol::{McpCancelSignal, McpExecutionContext};

/// Borrowed synchronous tool context after parsing & consuming raw `args` (`S4-2`).
#[derive(Clone, Copy)]
pub(crate) struct McpToolCtx<'a> {
    pub ctx: &'a McpExecutionContext,
    pub cancel: &'a dyn CancellationCheck,
}

impl<'a> McpToolCtx<'a> {
    pub(crate) fn from_parts(
        ctx: &'a McpExecutionContext,
        cancel: &'a dyn CancellationCheck,
    ) -> Self {
        Self { ctx, cancel }
    }

    pub(crate) fn parse<T: DeserializeOwned>(
        tool_name: &'static str,
        raw_args: Value,
    ) -> Result<T, ToolExecError> {
        parse_tool_args(tool_name, raw_args)
    }

    pub(crate) fn queries(&self) -> DocumentQueries<'_> {
        self.ctx.services().document_queries()
    }
    pub(crate) fn commands(&self) -> DocumentCommands<'_> {
        self.ctx.services().document_commands()
    }
    pub(crate) fn version_history(&self) -> VersionHistoryFacade<'_> {
        self.ctx.services().version_history()
    }
    pub(crate) fn proposals(&self) -> ProposalWorkflowFacade<'_> {
        self.ctx.services().proposal_workflow()
    }
    pub(crate) fn governance(&self) -> GovernanceDriftFacade<'_> {
        self.ctx.services().governance_drift()
    }
    pub(crate) fn render_export(&self) -> RenderExportFacade<'_> {
        self.ctx.services().render_export()
    }
    pub(crate) fn auth_model(&self) -> AuthModelFacade<'_> {
        self.ctx.services().auth_model()
    }
    pub(crate) fn proposal_persistence(&self) -> ProposalPersistenceDeps<'_> {
        ProposalPersistenceDeps {
            proposals: self.proposals(),
            nonce_source: self.ctx.nonce_source(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn propose_patch_deps(&self) -> ProposeTopologyPatchDeps<'_> {
        ProposeTopologyPatchDeps {
            queries: self.queries(),
            governance: self.governance(),
            persist: self.proposal_persistence(),
            policy_guard: self.ctx.policy(),
        }
    }
    pub(crate) fn commit_proposal_deps(&self) -> CommitProposalDeps<'_> {
        CommitProposalDeps {
            proposals: self.proposals(),
            policy_guard: self.ctx.policy(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn export_deps(&self) -> ExportArchitectureDeps<'_> {
        ExportArchitectureDeps {
            queries: self.queries(),
            render_export: self.render_export(),
            governance: self.governance(),
            policy_guard: self.ctx.policy(),
            export_writer: self.ctx.export_writer(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn restore_version_deps(&self) -> RequestRestoreVersionDeps<'_> {
        RequestRestoreVersionDeps {
            queries: self.queries(),
            version_facade: self.version_history(),
            proposals: self.proposals(),
            policy_guard: self.ctx.policy(),
            nonce_source: self.ctx.nonce_source(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn propose_page_deps(&self) -> ProposePageChangeDeps<'_> {
        ProposePageChangeDeps {
            queries: self.queries(),
            pages: self.ctx.services().page_commands(),
            persist: self.proposal_persistence(),
            policy_guard: self.ctx.policy(),
        }
    }
    pub(crate) fn delete_document_deps(&self) -> RequestDeleteDocumentDeps<'_> {
        RequestDeleteDocumentDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            policy_guard: self.ctx.policy(),
            nonce_source: self.ctx.nonce_source(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn architecture_review_deps(&self) -> ArchitectureReviewDeps<'_> {
        ArchitectureReviewDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            governance_drift: self.governance(),
            policy_guard: self.ctx.policy(),
            cancel: self.cancel,
        }
    }
    pub(crate) fn governance_proposal_deps(&self) -> GovernanceProposalDeps<'_> {
        GovernanceProposalDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            governance_drift: self.governance(),
            policy_guard: self.ctx.policy(),
            nonce_source: self.ctx.nonce_source(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn iac_import_deps(&self) -> IacImportPreviewDeps<'_> {
        IacImportPreviewDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            governance_drift: self.governance(),
            policy_guard: self.ctx.policy(),
            nonce_source: self.ctx.nonce_source(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn import_preview_deps(&self) -> ImportPreviewDeps<'_> {
        ImportPreviewDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            render_export: self.render_export(),
            policy_guard: self.ctx.policy(),
            nonce_source: self.ctx.nonce_source(),
            actor: self.ctx.actor(),
        }
    }
}

/// Borrowed asynchronous tool context after parsing & consuming raw `args` (`S4-2`).
#[derive(Clone, Copy)]
pub(crate) struct McpAsyncToolCtx<'a> {
    pub ctx: &'a McpExecutionContext,
    pub req_id: &'a Value,
    pub protocol_era: ProtocolEra,
    pub cancel: &'a McpCancelSignal,
    pub progress: &'a dyn AiProgressSink,
}

impl McpAsyncToolCtx<'_> {
    pub(crate) fn queries(&self) -> DocumentQueries<'_> {
        self.ctx.services().document_queries()
    }
    pub(crate) fn proposals(&self) -> ProposalWorkflowFacade<'_> {
        self.ctx.services().proposal_workflow()
    }
    pub(crate) fn pricing(&self) -> CloudPricingFacade<'_> {
        self.ctx.services().cloud_pricing()
    }
    pub(crate) fn ai_architect(&self) -> AiArchitectFacade<'_> {
        self.ctx.services().ai_architect()
    }
    pub(crate) fn gen_preview_deps(&self) -> GenerateArchitecturePreviewDeps<'_> {
        GenerateArchitecturePreviewDeps {
            auth_model: self.ctx.services().auth_model(),
            ai_architect: self.ai_architect(),
            policy_guard: self.ctx.policy(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn propose_ai_edit_deps(&self) -> ProposeAiEditDeps<'_> {
        ProposeAiEditDeps {
            queries: self.queries(),
            proposals: self.ctx.services().proposal_workflow(),
            ai_architect: self.ai_architect(),
            policy_guard: self.ctx.policy(),
            nonce_source: self.ctx.nonce_source(),
            actor: self.ctx.actor(),
        }
    }
    pub(crate) fn discover_preview_deps(&self) -> DiscoverPreviewDeps<'_> {
        DiscoverPreviewDeps {
            queries: self.queries(),
            proposals: self.ctx.services().proposal_workflow(),
            pricing: self.ctx.services().cloud_pricing(),
            policy_guard: self.ctx.policy(),
            nonce_source: self.ctx.nonce_source(),
            actor: self.ctx.actor(),
        }
    }

    pub(crate) fn architecture_review_deps(&self) -> ArchitectureReviewDeps<'_> {
        ArchitectureReviewDeps {
            queries: self.queries(),
            proposals: self.ctx.services().proposal_workflow(),
            governance_drift: self.ctx.services().governance_drift(),
            policy_guard: self.ctx.policy(),
            cancel: self.cancel.as_check(),
        }
    }
}

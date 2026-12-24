//! Ultra-thin per-invocation tool contexts exposing ONLY narrow facades & subsystem slices (`S4-2`).

use p2a_ai::AiProgressSink;
use p2a_application::{
    AiArchitectFacade, CloudPricingFacade, DocumentCommands, DocumentQueries,
    GovernanceDriftFacade, ProposalWorkflowFacade, RenderExportFacade, VersionHistoryFacade,
};
use p2a_ports::{ApprovalActor, CancellationCheck};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::era::ProtocolEra;
use crate::handlers::analysis::proposals::GovernanceProposalDeps;
use crate::handlers::analysis::ArchitectureReviewDeps;
use crate::handlers::documents::export_bundle::ExportArchitectureDeps;
use crate::handlers::documents::import_preview::ImportPreviewDeps;
use crate::handlers::documents::pages::ProposePageChangeDeps;
use crate::handlers::documents::proposals::RequestDeleteDocumentDeps;
use crate::handlers::documents::versions::RequestRestoreVersionDeps;
use crate::handlers::proposal_store::ProposalPersistenceDeps;
use crate::progress::McpCancelSignal;
use crate::rpc_framing::{parse_tool_args, ToolExecError};
use crate::state::McpExecutionContext;

/// Borrowed synchronous tool context after parsing & consuming raw `args` (`S4-2`).
pub(crate) struct McpToolCtx<'a> {
    pub ctx: &'a McpExecutionContext,
    pub actor: ApprovalActor,
    pub cancel: &'a dyn CancellationCheck,
}

impl<'a> McpToolCtx<'a> {
    pub(crate) fn from_parts(
        ctx: &'a McpExecutionContext,
        cancel: &'a dyn CancellationCheck,
    ) -> Self {
        let actor = ctx.actor();
        Self { ctx, actor, cancel }
    }

    pub(crate) fn parse<T: DeserializeOwned>(
        tool_name: &'static str,
        raw_args: Value,
    ) -> Result<T, ToolExecError> {
        parse_tool_args(tool_name, raw_args)
    }

    pub(crate) fn queries(&self) -> DocumentQueries<'_> {
        self.ctx.document_queries()
    }
    pub(crate) fn commands(&self) -> DocumentCommands<'_> {
        self.ctx.document_commands()
    }
    pub(crate) fn version_history(&self) -> VersionHistoryFacade<'_> {
        self.ctx.version_history()
    }
    pub(crate) fn proposals(&self) -> ProposalWorkflowFacade<'_> {
        self.ctx.proposal_workflow()
    }
    pub(crate) fn governance(&self) -> GovernanceDriftFacade<'_> {
        self.ctx.governance_drift()
    }
    pub(crate) fn render_export(&self) -> RenderExportFacade<'_> {
        self.ctx.render_export()
    }
    pub(crate) fn proposal_persistence(&self) -> ProposalPersistenceDeps<'_> {
        ProposalPersistenceDeps {
            proposals: self.proposals(),
            nonce_source: self.ctx.nonce_view(),
            actor: &self.actor,
        }
    }
    pub(crate) fn export_deps(&self) -> ExportArchitectureDeps<'_> {
        ExportArchitectureDeps {
            queries: self.queries(),
            render_export: self.render_export(),
            governance: self.governance(),
            policy_guard: self.ctx.policy_view(),
            actor: &self.actor,
        }
    }
    pub(crate) fn restore_version_deps(&self) -> RequestRestoreVersionDeps<'_> {
        RequestRestoreVersionDeps {
            queries: self.queries(),
            version_facade: self.version_history(),
            proposals: self.proposals(),
            policy_guard: self.ctx.policy_view(),
            nonce_source: self.ctx.nonce_view(),
            actor: &self.actor,
        }
    }
    pub(crate) fn propose_page_deps(&self) -> ProposePageChangeDeps<'_> {
        ProposePageChangeDeps {
            queries: self.queries(),
            pages: self.ctx.page_commands(),
            persist: self.proposal_persistence(),
            policy_guard: self.ctx.policy_view(),
        }
    }
    pub(crate) fn delete_document_deps(&self) -> RequestDeleteDocumentDeps<'_> {
        RequestDeleteDocumentDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            policy_guard: self.ctx.policy_view(),
            nonce_source: self.ctx.nonce_view(),
            actor: &self.actor,
        }
    }
    pub(crate) fn architecture_review_deps(&self) -> ArchitectureReviewDeps<'_> {
        ArchitectureReviewDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            governance_drift: self.governance(),
            policy_guard: self.ctx.policy_view(),
            cancel: self.cancel,
        }
    }
    pub(crate) fn governance_proposal_deps(&self) -> GovernanceProposalDeps<'_> {
        GovernanceProposalDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            governance_drift: self.governance(),
            policy_guard: self.ctx.policy_view(),
            nonce_source: self.ctx.nonce_view(),
            actor: &self.actor,
        }
    }
    pub(crate) fn import_preview_deps(&self) -> ImportPreviewDeps<'_> {
        ImportPreviewDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            render_export: self.render_export(),
            policy_guard: self.ctx.policy_view(),
            nonce_source: self.ctx.nonce_view(),
            actor: &self.actor,
        }
    }
}

/// Borrowed asynchronous tool context after parsing & consuming raw `args` (`S4-2`).
pub(crate) struct McpAsyncToolCtx<'a> {
    pub ctx: &'a McpExecutionContext,
    pub actor: ApprovalActor,
    pub req_id: &'a Value,
    pub protocol_era: ProtocolEra,
    pub cancel: &'a McpCancelSignal,
    pub progress: &'a dyn AiProgressSink,
}

impl McpAsyncToolCtx<'_> {
    pub(crate) fn queries(&self) -> DocumentQueries<'_> {
        self.ctx.document_queries()
    }
    pub(crate) fn proposals(&self) -> ProposalWorkflowFacade<'_> {
        self.ctx.proposal_workflow()
    }
    pub(crate) fn pricing(&self) -> CloudPricingFacade<'_> {
        self.ctx.cloud_pricing()
    }
    pub(crate) fn ai_architect(&self) -> AiArchitectFacade<'_> {
        self.ctx.ai_architect()
    }
    pub(crate) fn architecture_review_deps(&self) -> ArchitectureReviewDeps<'_> {
        ArchitectureReviewDeps {
            queries: self.queries(),
            proposals: self.proposals(),
            governance_drift: self.ctx.governance_drift(),
            policy_guard: self.ctx.policy_view(),
            cancel: self.cancel.as_check(),
        }
    }
}

pub(crate) struct McpSyncCall<'a> {
    pub ctx: &'a McpExecutionContext,
    pub tool_name: &'static str,
    pub args: Value,
    pub cancel: &'a dyn CancellationCheck,
}

impl<'a> McpSyncCall<'a> {
    pub(crate) fn split<T: DeserializeOwned>(self) -> Result<(McpToolCtx<'a>, T), ToolExecError> {
        let parsed = McpToolCtx::parse(self.tool_name, self.args)?;
        Ok((McpToolCtx::from_parts(self.ctx, self.cancel), parsed))
    }
}

pub(crate) struct McpAsyncCall<'a> {
    pub ctx: &'a McpExecutionContext,
    pub tool_name: &'static str,
    pub req_id: &'a Value,
    pub protocol_era: ProtocolEra,
    pub args: Value,
    pub cancel: &'a McpCancelSignal,
    pub progress: &'a dyn AiProgressSink,
}

impl<'a> McpAsyncCall<'a> {
    pub(crate) fn split<T: DeserializeOwned>(
        self,
    ) -> Result<(McpAsyncToolCtx<'a>, T), ToolExecError> {
        let parsed = McpToolCtx::parse(self.tool_name, self.args)?;
        let actor = self.ctx.actor();
        Ok((
            McpAsyncToolCtx {
                ctx: self.ctx,
                actor,
                req_id: self.req_id,
                protocol_era: self.protocol_era,
                cancel: self.cancel,
                progress: self.progress,
            },
            parsed,
        ))
    }
}

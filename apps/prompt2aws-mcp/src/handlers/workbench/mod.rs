//! Narrow workbench/discovery/IaC/sandbox/drift handler facade (`dispatch_sync`, `dispatch_async`, `read_pricing_resource`).

mod discovery;
mod iac_sim;
mod sandbox_spec;
mod workspace_drift;

use crate::handlers::call_ctx::McpAsyncToolCtx;
use crate::handlers::call_ctx::McpToolCtx;
use crate::handlers::call_ctx::{McpAsyncCall, McpSyncCall};
use crate::rpc_framing::{ToolExecError, ToolReplyPayload};
use crate::state::McpExecutionContext;
use crate::tools::EstimatePricingArgs;
use p2a_ports::BoxFuture;
use serde_json::Value;

fn iac_import_deps<'a>(c: &'a McpToolCtx<'a>) -> iac_sim::IacImportPreviewDeps<'a> {
    iac_sim::IacImportPreviewDeps {
        queries: c.queries(),
        proposals: c.proposals(),
        governance_drift: c.governance(),
        policy_guard: c.ctx.policy_view(),
        nonce_source: c.ctx.nonce_view(),
        actor: &c.actor,
    }
}

fn discover_preview_deps<'a>(c: &'a McpAsyncToolCtx<'a>) -> discovery::DiscoverPreviewDeps<'a> {
    discovery::DiscoverPreviewDeps {
        queries: c.queries(),
        proposals: c.proposals(),
        pricing: c.pricing(),
        policy_guard: c.ctx.policy_view(),
        nonce_source: c.ctx.nonce_view(),
        actor: &c.actor,
    }
}

pub(crate) fn dispatch_sync(call: McpSyncCall<'_>) -> Result<Value, ToolExecError> {
    match call.tool_name {
        "p2a_validate_iac" => {
            let (c, args) = call.split()?;
            iac_sim::validate_iac(&c.queries(), &c.governance(), args)
        }
        "p2a_import_iac_preview" => {
            let (c, args) = call.split()?;
            iac_sim::import_iac_preview(iac_import_deps(&c), args)
        }
        "p2a_import_cloudformation_preview" => {
            let (c, args) = call.split()?;
            iac_sim::import_cfn_preview(iac_import_deps(&c), args)
        }
        "p2a_propose_diagram_to_iac" => {
            let (c, args) = call.split()?;
            workspace_drift::propose_diagram_to_iac(c.governance_proposal_deps(), args)
        }
        "p2a_propose_iac_to_diagram" => {
            let (c, args) = call.split()?;
            workspace_drift::propose_iac_to_diagram(c.governance_proposal_deps(), args)
        }
        "p2a_list_workspace_iac_files" => {
            let (c, args) = call.split()?;
            workspace_drift::list_workspace_iac_files(&c.governance(), args)
        }
        "p2a_compare_workspace_drift" => {
            let (c, args) = call.split()?;
            workspace_drift::compare_workspace_drift(
                &c.governance(),
                c.ctx.policy_view(),
                c.ctx.nonce_view(),
                &c.actor,
                args,
            )
        }
        "p2a_list_audit_events" => {
            let (c, args) = call.split()?;
            workspace_drift::list_audit_events(c.ctx.policy_view(), args)
        }
        "p2a_generate_terraform" => {
            let (c, args) = call.split()?;
            iac_sim::generate_terraform(&c.queries(), &c.governance(), args)
        }
        "p2a_run_simulation" => {
            let (c, args) = call.split()?;
            iac_sim::run_simulation(&c.queries(), &c.governance(), args, c.cancel)
        }
        "p2a_generate_spec" => {
            let (c, args) = call.split()?;
            sandbox_spec::generate_spec(&c.queries(), &c.governance(), args)
        }
        other => Err(ToolExecError::internal(
            "INTERNAL_DISPATCH",
            format!("unknown workbench sync tool '{other}'"),
        )),
    }
}

pub(crate) fn dispatch_async<'a>(
    call: McpAsyncCall<'a>,
) -> BoxFuture<'a, Result<ToolReplyPayload, ToolExecError>> {
    match call.tool_name {
        "p2a_estimate_pricing" => Box::pin(async move {
            let (c, args) = call.split()?;
            iac_sim::estimate_pricing(
                &c.queries(),
                &c.proposals(),
                &c.pricing(),
                c.ctx.policy_view(),
                args,
                c.cancel.as_check(),
            )
            .await
            .map(ToolReplyPayload::Json)
        }),
        "p2a_discover_preview" => Box::pin(async move {
            let (c, args) = call.split()?;
            discovery::discover_preview(discover_preview_deps(&c), args, c.cancel.as_check())
                .await
                .map(ToolReplyPayload::Json)
        }),
        "p2a_ministack_sandbox" => Box::pin(async move {
            let (c, args) = call.split()?;
            sandbox_spec::ministack_sandbox(&c.queries(), &c.pricing(), args, c.cancel.as_check())
                .await
                .map(ToolReplyPayload::Json)
        }),
        other => {
            let msg = format!("unknown workbench async tool '{other}'");
            Box::pin(async move { Err(ToolExecError::internal("INTERNAL_DISPATCH", msg)) })
        }
    }
}

pub(crate) fn read_pricing_resource(
    ctx: &McpExecutionContext,
    args: EstimatePricingArgs,
) -> Result<Value, ToolExecError> {
    iac_sim::estimate_pricing_offline(
        &ctx.document_queries(),
        &ctx.proposal_workflow(),
        &ctx.cloud_pricing(),
        ctx.policy_view(),
        args,
    )
}

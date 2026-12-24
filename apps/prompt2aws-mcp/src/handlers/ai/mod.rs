//! Narrow AI tool handler facade (`dispatch_sync`, `dispatch_async`, `read_models_resource`).

mod generate;
mod proposals;
mod workbench;

use p2a_ports::BoxFuture;
use serde_json::Value;

use crate::handlers::call_ctx::{McpAsyncCall, McpSyncCall, McpToolCtx};
use crate::handlers::proposal_store::ProposalPersistenceDeps;
use crate::rpc_framing::{ToolExecError, ToolReplyPayload};
use crate::state::McpExecutionContext;
use crate::tools::ListModelProfilesArgs;

fn propose_patch_deps<'a>(c: &'a McpToolCtx<'a>) -> proposals::ProposeTopologyPatchDeps<'a> {
    proposals::ProposeTopologyPatchDeps {
        queries: c.queries(),
        governance: c.governance(),
        persist: ProposalPersistenceDeps {
            proposals: c.proposals(),
            nonce_source: c.ctx.nonce_view(),
            actor: &c.actor,
        },
        policy_guard: c.ctx.policy_view(),
    }
}

fn commit_proposal_deps<'a>(c: &'a McpToolCtx<'a>) -> proposals::CommitProposalDeps<'a> {
    proposals::CommitProposalDeps {
        proposals: c.proposals(),
        policy_guard: c.ctx.policy_view(),
        actor: &c.actor,
    }
}

fn gen_preview_deps<'a>(
    c: &'a crate::handlers::call_ctx::McpAsyncToolCtx<'a>,
) -> generate::GenerateArchitecturePreviewDeps<'a> {
    generate::GenerateArchitecturePreviewDeps {
        auth_model: c.ctx.auth_model(),
        ai_architect: c.ai_architect(),
        policy_guard: c.ctx.policy_view(),
        actor: &c.actor,
    }
}

fn propose_ai_edit_deps<'a>(
    c: &'a crate::handlers::call_ctx::McpAsyncToolCtx<'a>,
) -> workbench::ProposeAiEditDeps<'a> {
    workbench::ProposeAiEditDeps {
        queries: c.queries(),
        proposals: c.proposals(),
        ai_architect: c.ai_architect(),
        policy_guard: c.ctx.policy_view(),
        nonce_source: c.ctx.nonce_view(),
        actor: &c.actor,
    }
}

pub(crate) fn dispatch_sync(call: McpSyncCall<'_>) -> Result<Value, ToolExecError> {
    match call.tool_name {
        "p2a_list_model_profiles" => {
            let (c, args) = call.split()?;
            workbench::list_model_profiles(&c.ctx.auth_model(), args)
        }
        "p2a_propose_topology_patch" => {
            let (c, args) = call.split()?;
            proposals::propose_topology_patch(propose_patch_deps(&c), args)
        }
        "p2a_commit_proposal" => {
            let (c, args) = call.split()?;
            proposals::commit_proposal(commit_proposal_deps(&c), args)
        }
        other => Err(ToolExecError::internal(
            "INTERNAL_DISPATCH",
            format!("unknown AI sync tool '{other}'"),
        )),
    }
}

pub(crate) fn dispatch_async<'a>(
    call: McpAsyncCall<'a>,
) -> BoxFuture<'a, Result<ToolReplyPayload, ToolExecError>> {
    match call.tool_name {
        "p2a_ask_architecture" => Box::pin(async move {
            let (c, args) = call.split()?;
            workbench::ask_architecture(
                &c.queries(),
                &c.ai_architect(),
                &c.actor,
                args,
                c.cancel.as_check(),
                c.progress,
            )
            .await
            .map(ToolReplyPayload::Json)
        }),
        "p2a_propose_ai_edit" => Box::pin(async move {
            let (c, args) = call.split()?;
            workbench::propose_ai_edit(
                propose_ai_edit_deps(&c),
                args,
                c.cancel.as_check(),
                c.progress,
            )
            .await
            .map(ToolReplyPayload::Json)
        }),
        "p2a_distill_spec" => Box::pin(async move {
            let (c, args) = call.split()?;
            generate::distill_spec(
                &c.ai_architect(),
                &c.actor,
                args,
                c.cancel.as_check(),
                c.progress,
            )
            .await
            .map(ToolReplyPayload::Json)
        }),
        "p2a_generate_architecture_preview" => Box::pin(async move {
            let (c, args) = call.split()?;
            generate::generate_architecture_preview(
                gen_preview_deps(&c),
                args,
                c.cancel.as_check(),
                c.progress,
            )
            .await
            .map(ToolReplyPayload::Json)
        }),
        other => {
            let msg = format!("unknown AI async tool '{other}'");
            Box::pin(async move { Err(ToolExecError::internal("INTERNAL_DISPATCH", msg)) })
        }
    }
}

pub(crate) fn read_models_resource(ctx: &McpExecutionContext) -> Result<Value, ToolExecError> {
    workbench::list_model_profiles(&ctx.auth_model(), ListModelProfilesArgs {})
}

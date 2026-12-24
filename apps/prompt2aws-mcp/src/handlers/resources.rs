//! Handler-backed MCP resource reads (`p2a://models`, `p2a://proposals/*`, `p2a://documents/*`).

use std::collections::BTreeSet;

use p2a_application::{EffectiveMcpPolicy, ReviewDocumentRequest};
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use super::ai;
use super::analysis;
use super::documents;
use super::documents::visual_preview::{self, PreviewPngResourceReq};
use super::documents::{proposals, versions};
use super::proposal_store::open_document_or_not_found;
use super::workbench;
use crate::resource_policy::{
    disabled_resource_err, is_resource_policy_visible, parse_query_map, parse_section_query,
    policy_denied_resource_err, resource_json_contents, resource_mapped_tool,
    split_document_resource_uri, validate_resource_id, DocumentResourceReadKind,
};
use crate::rpc_framing::{unix_now_secs, ToolExecError};
use crate::state::McpExecutionContext;
use crate::tools::{
    EstimatePricingArgs, GetHistoryStatusArgs, GetProposalArgs, GetTopologyArgs, ListPagesArgs,
    ListVersionsArgs, ToolToolset, ValidateArchitectureArgs,
};

pub(crate) enum HandlerResourceOutcome {
    Json(Value),
    PrebuiltBinary(Value),
}

pub(crate) struct DocumentResourceReadRequest<'a> {
    pub base_uri: &'a str,
    pub full_uri: &'a str,
    pub query_str: &'a str,
    pub policy: &'a EffectiveMcpPolicy,
    pub enabled: &'a BTreeSet<ToolToolset>,
    pub req_id: &'a Value,
    pub preacquired_preview_permit: bool,
}

pub(crate) fn read_handler_resource(
    ctx: &McpExecutionContext,
    uri: &str,
    policy: &EffectiveMcpPolicy,
    enabled: &BTreeSet<ToolToolset>,
    req_id: &Value,
    preacquired_preview_permit: bool,
    cancel: &dyn CancellationCheck,
) -> Result<HandlerResourceOutcome, (i32, String)> {
    let (base_uri, query_str) = uri.split_once('?').unwrap_or((uri, ""));
    if base_uri == "p2a://models" {
        if !enabled.contains(&ToolToolset::Ai) {
            return Err(disabled_resource_err(uri));
        }
        if !is_resource_policy_visible(policy, base_uri) {
            return Err(policy_denied_resource_err(
                uri,
                resource_mapped_tool(base_uri),
            ));
        }
        let payload = ai::read_models_resource(ctx).map_err(ToolExecError::into_rpc_pair)?;
        return Ok(HandlerResourceOutcome::Json(resource_json_contents(
            uri, &payload,
        )));
    }
    if base_uri.starts_with("p2a://documents/") {
        return read_document_resource(
            ctx,
            DocumentResourceReadRequest {
                base_uri,
                full_uri: uri,
                query_str,
                policy,
                enabled,
                req_id,
                preacquired_preview_permit,
            },
            cancel,
        );
    }
    if base_uri.starts_with("p2a://proposals/") {
        let payload = read_proposal_resource(ctx, uri, policy, enabled)?;
        return Ok(HandlerResourceOutcome::Json(resource_json_contents(
            uri, &payload,
        )));
    }
    Err((-32004, format!("unknown resource URI '{uri}'")))
}

fn read_proposal_resource(
    ctx: &McpExecutionContext,
    uri: &str,
    policy: &EffectiveMcpPolicy,
    enabled: &BTreeSet<ToolToolset>,
) -> Result<Value, (i32, String)> {
    let (base_uri, query_str) = uri.split_once('?').unwrap_or((uri, ""));
    if !enabled.contains(&ToolToolset::Lifecycle) {
        return Err(disabled_resource_err(uri));
    }
    if !is_resource_policy_visible(policy, base_uri) {
        return Err(policy_denied_resource_err(
            uri,
            resource_mapped_tool(base_uri),
        ));
    }
    let rest = base_uri
        .strip_prefix("p2a://proposals/")
        .unwrap_or_default();
    let pid = validate_resource_id(rest)?;
    let q = parse_query_map(query_str);
    let args = GetProposalArgs {
        proposal_id: pid.to_string(),
        document_id: q.get("document_id").cloned(),
        page_id: q.get("page_id").cloned(),
        section: parse_section_query(&q)?,
        cursor: q.get("cursor").cloned(),
        limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
    };
    proposals::get_proposal(&ctx.proposal_workflow(), ctx.policy_view(), args)
        .map_err(ToolExecError::into_rpc_pair)
}

fn read_document_resource(
    ctx: &McpExecutionContext,
    req: DocumentResourceReadRequest<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<HandlerResourceOutcome, (i32, String)> {
    let Some((raw_id, spec)) = split_document_resource_uri(req.base_uri) else {
        return Err((
            -32004,
            format!("unknown document resource '{}'", req.base_uri),
        ));
    };
    if !req.enabled.contains(&spec.toolset) {
        return Err(disabled_resource_err(req.base_uri));
    }
    if !is_resource_policy_visible(req.policy, req.base_uri) {
        return Err(policy_denied_resource_err(
            req.full_uri,
            resource_mapped_tool(req.base_uri),
        ));
    }
    let doc_id = validate_resource_id(raw_id)?;
    let q = parse_query_map(req.query_str);
    let queries = ctx.document_queries();
    if spec.read_kind == DocumentResourceReadKind::PreviewPng {
        let render_export = ctx.render_export();
        let preview_req = PreviewPngResourceReq {
            doc_id,
            uri: req.full_uri,
            query: &q,
            req_id: req.req_id,
        };
        let binary_val = if req.preacquired_preview_permit {
            visual_preview::render_preview_png_resource_with_permit(
                &queries,
                &render_export,
                preview_req,
                cancel,
            )?
        } else {
            visual_preview::render_preview_png_resource(
                &queries,
                &render_export,
                ctx,
                preview_req,
                cancel,
            )?
        };
        return Ok(HandlerResourceOutcome::PrebuiltBinary(binary_val));
    }

    let payload = match spec.read_kind {
        DocumentResourceReadKind::Topology => documents::get_topology(
            &queries,
            GetTopologyArgs {
                document_id: doc_id.to_string(),
                page_id: q.get("page_id").cloned(),
                section: parse_section_query(&q)?,
                cursor: q.get("cursor").cloned(),
                limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
            },
        ),
        DocumentResourceReadKind::Validation => analysis::validate_architecture(
            &queries,
            ValidateArchitectureArgs {
                document_id: doc_id.to_string(),
                strict_aws: q.get("strict_aws").is_some_and(|v| v == "true"),
            },
        ),
        DocumentResourceReadKind::Pages => documents::list_pages(
            &queries,
            ListPagesArgs {
                document_id: doc_id.to_string(),
            },
        ),
        DocumentResourceReadKind::Review => {
            let doc = open_document_or_not_found(&queries, doc_id)
                .map_err(ToolExecError::into_rpc_pair)?;
            let bundle = ctx
                .governance_drift()
                .review_document_with_budget_policy(ReviewDocumentRequest {
                    doc: &doc,
                    policy_budget_usd: req.policy.governance_monthly_budget_usd,
                    request_budget_usd: None,
                    waivers: Vec::new(),
                    now_epoch_secs: unix_now_secs(),
                    strict_guardrails: false,
                    include_not_applicable: false,
                })
                .map_err(|e| ToolExecError::from_app_err(e).into_rpc_pair())?;
            Ok(json!({
                "document_id": doc.meta.id,
                "document_revision": doc.document_revision,
                "bundle": bundle
            }))
        }
        DocumentResourceReadKind::Pricing => workbench::read_pricing_resource(
            ctx,
            EstimatePricingArgs {
                document_id: Some(doc_id.to_string()),
                proposal_id: None,
                region: q.get("region").cloned(),
                page_id: q.get("page_id").cloned(),
                what_if_overrides: Vec::new(),
                workload_preset: q.get("workload_preset").cloned(),
                monthly_budget_usd: None,
                online: false,
                profile: None,
                force_refresh: false,
            },
        ),
        DocumentResourceReadKind::Versions => versions::list_versions(
            &ctx.version_history(),
            ListVersionsArgs {
                document_id: doc_id.to_string(),
                limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
                offset: None,
                cursor: q.get("cursor").cloned(),
            },
        ),
        DocumentResourceReadKind::History => versions::get_history_status(
            &queries,
            &ctx.version_history(),
            GetHistoryStatusArgs {
                document_id: doc_id.to_string(),
            },
        ),
        DocumentResourceReadKind::PreviewPng => {
            return Err((
                -32004,
                format!("unknown document resource '{}'", req.base_uri),
            ))
        }
    }
    .map_err(ToolExecError::into_rpc_pair)?;

    Ok(HandlerResourceOutcome::Json(resource_json_contents(
        req.full_uri,
        &payload,
    )))
}

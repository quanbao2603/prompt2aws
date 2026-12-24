//! Read-only Architecture Specification generation (`p2a_generate_spec`) and strictly
//! loopback-confined local MiniStack sandbox (`p2a_ministack_sandbox`) MCP handlers.

use p2a_application::{
    normalize_ministack_target, CloudPricingFacade, DocumentQueries, GenerateSpecRequest,
    GovernanceDriftFacade, HybridSimulationRequest,
};
use p2a_ports::ministack_sandbox::SandboxConsoleRequest;
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::handlers::proposal_store::open_document_or_not_found;
use crate::rpc_framing::ToolExecError;
use crate::tools::{GenerateSpecArgs, MiniStackSandboxActionArg, MiniStackSandboxArgs};

pub(crate) fn generate_spec(
    queries: &DocumentQueries<'_>,
    governance_drift: &GovernanceDriftFacade<'_>,
    args: GenerateSpecArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let spec = governance_drift
        .generate_architecture_spec(
            &doc,
            &GenerateSpecRequest {
                page_id: args.page_id,
                region: args.region,
                include_pricing: true,
                include_findings: true,
                now_epoch_secs: 0,
            },
        )
        .map_err(ToolExecError::from_app_err)?;
    Ok(json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "spec": spec
    }))
}

fn normalize_endpoint_and_region(
    pricing: &CloudPricingFacade<'_>,
    endpoint: Option<String>,
    region: Option<String>,
) -> Result<(String, String), ToolExecError> {
    let (raw_endpoint, region) = normalize_ministack_target(endpoint.as_deref(), region.as_deref());
    let validated_endpoint = pricing
        .validate_loopback_http_endpoint(&raw_endpoint)
        .map_err(ToolExecError::from_app_err)?;
    Ok((validated_endpoint, region))
}

pub(crate) async fn ministack_sandbox(
    queries: &DocumentQueries<'_>,
    pricing: &CloudPricingFacade<'_>,
    args: MiniStackSandboxArgs,
    cancel: &dyn CancellationCheck,
) -> Result<Value, ToolExecError> {
    let page_id = args
        .page_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    match args.action {
        MiniStackSandboxActionArg::Plan => {
            let doc_id = args.document_id.as_deref().ok_or_else(|| {
                ToolExecError::invalid_input(
                    "MISSING_DOCUMENT_ID",
                    "document_id is required for action 'plan'",
                )
            })?;
            let doc = open_document_or_not_found(queries, doc_id)?;
            let report = pricing
                .plan_ministack_sandbox(&doc, page_id.as_deref())
                .map_err(ToolExecError::from_app_err)?;
            Ok(json!({
                "action": "plan",
                "document_id": doc.meta.id,
                "plan": report
            }))
        }
        MiniStackSandboxActionArg::Deploy => {
            let (endpoint, region) =
                normalize_endpoint_and_region(pricing, args.endpoint, args.region)?;
            let doc_id = args.document_id.as_deref().ok_or_else(|| {
                ToolExecError::invalid_input(
                    "MISSING_DOCUMENT_ID",
                    "document_id is required for action 'deploy'",
                )
            })?;
            let doc = open_document_or_not_found(queries, doc_id)?;
            let report = pricing
                .deploy_ministack_sandbox(&doc, page_id.as_deref(), &endpoint, &region, cancel)
                .await
                .map_err(ToolExecError::from_app_err)?;
            Ok(json!({
                "action": "deploy",
                "document_id": doc.meta.id,
                "deploy": report
            }))
        }
        MiniStackSandboxActionArg::Teardown => {
            let (endpoint, region) =
                normalize_endpoint_and_region(pricing, args.endpoint, args.region)?;
            let doc_id = args.document_id.as_deref().ok_or_else(|| {
                ToolExecError::invalid_input(
                    "MISSING_DOCUMENT_ID",
                    "document_id is required for action 'teardown'",
                )
            })?;
            let doc = open_document_or_not_found(queries, doc_id)?;
            let report = pricing
                .teardown_ministack_sandbox(&doc, page_id.as_deref(), &endpoint, &region, cancel)
                .await
                .map_err(ToolExecError::from_app_err)?;
            Ok(json!({
                "action": "teardown",
                "document_id": doc.meta.id,
                "teardown": report
            }))
        }
        MiniStackSandboxActionArg::Console => {
            let (endpoint, region) =
                normalize_endpoint_and_region(pricing, args.endpoint, args.region)?;
            let service_kind = args.service_kind.ok_or_else(|| {
                ToolExecError::invalid_input(
                    "INVALID_INPUT",
                    "service_kind is required for action 'console'",
                )
            })?;
            let resource_name = args
                .resource_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    ToolExecError::invalid_input(
                        "INVALID_INPUT",
                        "resource_name is required for action 'console'",
                    )
                })?;
            let action = args
                .console_action
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    ToolExecError::invalid_input(
                        "INVALID_INPUT",
                        "console_action is required for action 'console'",
                    )
                })?;
            let kind = service_kind.into_kind();
            if !kind.has_console() {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_SERVICE",
                    format!(
                        "Mini-Console is not available for service '{}'",
                        kind.as_str()
                    ),
                ));
            }
            let resp = pricing
                .execute_ministack_console(
                    &SandboxConsoleRequest {
                        endpoint,
                        region,
                        service_kind: kind,
                        resource_name,
                        action,
                        payload: args.payload.unwrap_or_else(|| json!({})),
                    },
                    cancel,
                )
                .await
                .map_err(ToolExecError::from_app_err)?;
            Ok(json!({
                "action": "console",
                "result": resp
            }))
        }
        MiniStackSandboxActionArg::SimulateHybrid => {
            let (endpoint, region) =
                normalize_endpoint_and_region(pricing, args.endpoint, args.region)?;
            let doc_id = args.document_id.as_deref().ok_or_else(|| {
                ToolExecError::invalid_input(
                    "MISSING_DOCUMENT_ID",
                    "document_id is required for action 'simulate_hybrid'",
                )
            })?;
            let doc = open_document_or_not_found(queries, doc_id)?;
            let outcome = pricing
                .simulate_hybrid_with_ministack(
                    &doc,
                    &HybridSimulationRequest {
                        page_id,
                        endpoint,
                        region,
                        seed: args.seed,
                        initial_requests: args.initial_requests,
                        max_events: args.max_events,
                        node_ids: args.node_ids.unwrap_or_default(),
                    },
                    cancel,
                )
                .await
                .map_err(ToolExecError::from_app_err)?;
            Ok(json!({
                "action": "simulate_hybrid",
                "document_id": doc.meta.id,
                "probes": outcome.probes,
                "simulation": outcome.simulation,
                "provenance": outcome.provenance
            }))
        }
    }
}

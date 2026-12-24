//! MCP `DQA-1b` Q2 tests:
//! - `initialize` advertises `capabilities.experimental.edge_description` and `max_edge_description_bytes`
//! - `p2a_propose_topology_patch` -> `p2a_get_proposal` -> `p2a_commit_proposal` -> `p2a_get_topology`
//!   round-trips `Edge.description` (set / omitted / `null` clear), redacts secrets via `Redactor`,
//!   strips approval internals & `layout_overrides`, preserves pins, and stays within MCP frame budgets.

use std::sync::Arc;

use p2a_application::{
    AppServices, DecideProposalCasRequest, McpProposalDecision, McpProposalDecisionOutcome,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::ApprovalActor;
use p2a_schema::layout::{EdgeLayoutOverride, Point2D};
use p2a_schema::{
    fingerprint_topology, parse_yaml, ArchitectureDocument, MAX_EDGE_DESCRIPTION_BYTES,
};
use prompt2aws_mcp::{ExportWriteFn, McpSession, MCP_INITIALIZE_2025_06_18, TARGET_PREVIEW_BYTES};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[allow(dead_code)]
fn proposal_now(services: &p2a_application::AppServices, proposal_id: &str) -> u64 {
    services
        .proposal_workflow()
        .get_run(proposal_id)
        .ok()
        .flatten()
        .map(|r| r.created_at_epoch_secs)
        .unwrap_or(4_102_444_800)
}

fn setup_mcp(
    label: &str,
) -> Result<(McpSession, Arc<AppServices>, std::path::PathBuf), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_mcp_dqa1_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    let writer: ExportWriteFn = container.workspace_bytes_writer();
    let session = McpSession::new(services, writer);
    let svc = session.shared_state();
    let _ = svc;
    Ok((session, container.services(), dir))
}

fn call_raw(
    session: &mut McpSession,
    req: Value,
) -> Result<(String, Value), Box<dyn std::error::Error>> {
    let raw = session
        .handle_line(&req.to_string())
        .ok_or("expected JSON-RPC reply")?;
    let val: Value = serde_json::from_str(&raw)?;
    Ok((raw, val))
}

fn now_secs() -> u64 {
    4_102_444_800
}

fn approve_and_commit_patch(
    session: &mut McpSession,
    services: &AppServices,
    doc_id: &str,
    expected_rev: u64,
    patch_val: Value,
    req_id: u64,
    _now: u64,
) -> Result<(String, Value), Box<dyn std::error::Error>> {
    let (prop_raw, prop_res) = call_raw(
        session,
        json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": {
                    "document_id": doc_id,
                    "patch_json": patch_val.to_string()
                }
            }
        }),
    )?;
    assert_eq!(
        prop_res["result"]["isError"], false,
        "prop failed: {prop_raw}"
    );
    assert_eq!(
        prop_res["result"]["structuredContent"]["status"],
        "pending_approval"
    );
    assert!(!prop_raw.contains("approval_binding"));
    assert!(!prop_raw.contains("token_id"));
    assert!(!prop_raw.contains("signature"));

    let proposal_id = prop_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .ok_or("missing proposal_id")?
        .to_string();

    // Inspect proposal edges via p2a_get_proposal (bounded, redacted, zero secrets/layouts)
    let (get_prop_raw, get_prop_res) = call_raw(
        session,
        json!({
            "jsonrpc": "2.0",
            "id": req_id + 1,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_proposal",
                "arguments": {
                    "proposal_id": proposal_id,
                    "document_id": doc_id,
                    "section": "edges"
                }
            }
        }),
    )?;
    assert_eq!(get_prop_res["result"]["isError"], false);
    assert!(!get_prop_raw.contains("approval_binding"));
    assert!(!get_prop_raw.contains("layout_overrides"));
    assert!(!get_prop_raw.contains("AKIAIOSFODNN7EXAMPLE"));

    let decision = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: proposal_id.clone(),
            document_id: Some(doc_id.to_string()),
            decision: McpProposalDecision::MarkApproved {
                nonce: format!("human-nonce-{req_id}"),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(expected_rev),
            expected_state_revision: Some(0),
            now_epoch_secs: proposal_now(services, &proposal_id),
        })?;
    assert!(matches!(
        decision,
        McpProposalDecisionOutcome::MarkedApproved { .. }
    ));

    let (commit_raw, commit_res) = call_raw(
        session,
        json!({
            "jsonrpc": "2.0",
            "id": req_id + 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": doc_id,
                    "proposal_id": proposal_id,
                    "expected_document_revision": expected_rev
                }
            }
        }),
    )?;
    assert_eq!(
        commit_res["result"]["isError"], false,
        "commit failed: {commit_raw}"
    );
    Ok((get_prop_raw, get_prop_res))
}

#[test]
fn mcp_initialize_and_edge_description_round_trip_redaction_and_frame_budget() -> TestResult {
    let (mut session, services, dir) = setup_mcp("round_trip")?;
    let now = now_secs();

    // 1. initialize advertises edge_description capability additively
    let (_init_raw, init_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": MCP_INITIALIZE_2025_06_18,
                "clientInfo": { "name": "dqa1-agent" }
            }
        }),
    )?;
    assert_eq!(
        init_res["result"]["capabilities"]["experimental"]["edge_description"],
        true
    );
    assert_eq!(
        init_res["result"]["capabilities"]["experimental"]["max_edge_description_bytes"],
        MAX_EDGE_DESCRIPTION_BYTES
    );
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());

    // Seed document with a pinned edge waypoint
    let mut doc: ArchitectureDocument = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "mcp_edge_desc_doc".to_string();
    let edge_id = doc.pages[0].topology.edges[0].id.clone();
    doc.pages[0].layout_overrides.edges.insert(
        edge_id.clone(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 180.0, y: 95.0 }],
            ..Default::default()
        },
    );
    services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed",
        None,
        now,
    )?;

    // 2. Patch edge description (including a secret sentinel) -> verify p2a_get_proposal redacts secret
    let fp0 = fingerprint_topology(&doc)?;
    let (prop_edges_raw, prop_edges_res) = approve_and_commit_patch(
        &mut session,
        &services,
        "mcp_edge_desc_doc",
        0,
        json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": fp0,
            "summary": "Set edge description with secret sentinel",
            "source": { "actor": { "mcp_agent": "dqa1-agent" }, "request_id": "dqa1-1" },
            "operations": [{
                "op": "update_edge",
                "id": edge_id,
                "changes": {
                    "description": "Signed request using key AKIAIOSFODNN7EXAMPLE over HTTPS"
                }
            }]
        }),
        10,
        now + 1,
    )?;
    assert!(!prop_edges_raw.contains("AKIAIOSFODNN7EXAMPLE"));
    let prop_desc = prop_edges_res["result"]["structuredContent"]["items"][0]["description"]
        .as_str()
        .unwrap_or_default();
    assert!(prop_desc.contains("[REDACTED]"));
    assert!(prop_desc.contains("over HTTPS"));

    // 3. p2a_get_topology returns redacted description and omits layout_overrides
    let (topo_raw, topo_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_topology",
                "arguments": { "document_id": "mcp_edge_desc_doc", "section": "edges" }
            }
        }),
    )?;
    assert_eq!(topo_res["result"]["isError"], false);
    assert!(!topo_raw.contains("layout_overrides"));
    assert!(!topo_raw.contains("AKIAIOSFODNN7EXAMPLE"));
    let live_desc = topo_res["result"]["structuredContent"]["items"][0]["description"]
        .as_str()
        .unwrap_or_default();
    assert!(live_desc.contains("[REDACTED]"));
    assert!(live_desc.contains("over HTTPS"));

    // 4. UpdateEdge with description omitted preserves existing description and layout_overrides
    let live_doc1 = services
        .document_queries()
        .get_document("mcp_edge_desc_doc")?
        .ok_or("missing doc after commit 1")?;
    assert!(live_doc1.pages[0]
        .layout_overrides
        .edges
        .contains_key(&edge_id));
    let fp1 = fingerprint_topology(&live_doc1)?;
    approve_and_commit_patch(
        &mut session,
        &services,
        "mcp_edge_desc_doc",
        1,
        json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": fp1,
            "summary": "Update label omitting description",
            "source": { "actor": { "mcp_agent": "dqa1-agent" }, "request_id": "dqa1-2" },
            "operations": [{
                "op": "update_edge",
                "id": edge_id,
                "changes": { "label": "HTTPS Call" }
            }]
        }),
        30,
        now + 2,
    )?;
    let live_doc2 = services
        .document_queries()
        .get_document("mcp_edge_desc_doc")?
        .ok_or("missing doc after commit 2")?;
    let desc2 = live_doc2.pages[0].topology.edges[0]
        .description
        .as_deref()
        .unwrap_or_default();
    assert!(!desc2.contains("AKIAIOSFODNN7EXAMPLE"));
    assert_eq!(desc2, "Signed request using key [REDACTED] over HTTPS");
    assert!(live_doc2.pages[0]
        .layout_overrides
        .edges
        .contains_key(&edge_id));

    // 4b. Benign non-secret Edge.description round-trips verbatim across propose -> get_proposal -> commit -> get_topology
    let fp_benign = fingerprint_topology(&live_doc2)?;
    let (_prop_benign_raw, prop_benign_res) = approve_and_commit_patch(
        &mut session,
        &services,
        "mcp_edge_desc_doc",
        2,
        json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": fp_benign,
            "summary": "Set benign edge description",
            "source": { "actor": { "mcp_agent": "dqa1-agent" }, "request_id": "dqa1-2b" },
            "operations": [{
                "op": "update_edge",
                "id": edge_id,
                "changes": { "description": "TLS 1.3 with SigV4 auth; timeout 3s" }
            }]
        }),
        35,
        now + 2,
    )?;
    assert_eq!(
        prop_benign_res["result"]["structuredContent"]["items"][0]["description"].as_str(),
        Some("TLS 1.3 with SigV4 auth; timeout 3s")
    );
    let (_topo_benign_raw, topo_benign_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 39,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_topology",
                "arguments": { "document_id": "mcp_edge_desc_doc", "section": "edges" }
            }
        }),
    )?;
    assert_eq!(
        topo_benign_res["result"]["structuredContent"]["items"][0]["description"].as_str(),
        Some("TLS 1.3 with SigV4 auth; timeout 3s")
    );

    // 5. UpdateEdge with description: null clears description while preserving layout_overrides
    let live_doc2_benign = services
        .document_queries()
        .get_document("mcp_edge_desc_doc")?
        .ok_or("missing doc after benign commit")?;
    let fp2 = fingerprint_topology(&live_doc2_benign)?;
    approve_and_commit_patch(
        &mut session,
        &services,
        "mcp_edge_desc_doc",
        3,
        json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": fp2,
            "summary": "Clear edge description",
            "source": { "actor": { "mcp_agent": "dqa1-agent" }, "request_id": "dqa1-3" },
            "operations": [{
                "op": "update_edge",
                "id": edge_id,
                "changes": { "description": null }
            }]
        }),
        40,
        now + 3,
    )?;
    let live_doc3 = services
        .document_queries()
        .get_document("mcp_edge_desc_doc")?
        .ok_or("missing doc after commit 3")?;
    assert_eq!(live_doc3.pages[0].topology.edges[0].description, None);
    assert!(live_doc3.pages[0]
        .layout_overrides
        .edges
        .contains_key(&edge_id));

    // 6. Many 16 KiB Edge.description entries paginate cleanly under TARGET_PREVIEW_BYTES (256 KiB)
    let mut big_doc = live_doc3;
    big_doc.meta.id = "mcp_big_edge_desc".to_string();
    big_doc.document_revision = 0;
    let tmpl_edge = big_doc.pages[0].topology.edges[0].clone();
    big_doc.pages[0].topology.edges.clear();
    for i in 0..12usize {
        let mut e = tmpl_edge.clone();
        e.id = format!("e_big_{i}");
        e.description = Some("d".repeat(MAX_EDGE_DESCRIPTION_BYTES));
        big_doc.pages[0].topology.edges.push(e);
    }
    services.document_commands().save_document(
        None,
        &big_doc,
        &ApprovalActor::CliUser,
        "big edges",
        None,
        now + 4,
    )?;

    let (def_raw, def_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 50,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_topology",
                "arguments": { "document_id": "mcp_big_edge_desc" }
            }
        }),
    )?;
    assert_eq!(def_res["result"]["isError"], false);
    assert_eq!(def_res["result"]["structuredContent"]["truncated"], true);
    assert!(def_raw.len() <= TARGET_PREVIEW_BYTES);

    let (page_raw, page_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 51,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_topology",
                "arguments": { "document_id": "mcp_big_edge_desc", "section": "edges", "limit": 20 }
            }
        }),
    )?;
    assert_eq!(page_res["result"]["isError"], false);
    assert_eq!(page_res["result"]["structuredContent"]["has_more"], true);
    assert!(
        page_raw.len() <= TARGET_PREVIEW_BYTES,
        "paginated large edge description frame exceeded 256 KiB ({} bytes)",
        page_raw.len()
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

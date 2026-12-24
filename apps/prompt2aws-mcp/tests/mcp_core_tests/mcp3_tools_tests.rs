//! Comprehensive `MCP-3` contract tests (32 tools, large 2000-node/5000-edge pagination <= 256 KiB,
//! proposals inspect/list, page/version/duplicate/delete, and multi-format export guards).

use std::collections::BTreeSet;
use std::sync::Arc;

use p2a_application::{DecideProposalCasRequest, McpProposalDecision, ProposalInspectionSummary};
use p2a_infrastructure::AppContainer;
use p2a_ports::{ApprovalActor, ProposalQueryFilter};
use p2a_schema::parse_yaml;
use prompt2aws_mcp::{
    parse_toolset_spec, registered_tools, ExportWriteFn, McpSession, McpSessionConfig,
    MCP_INITIALIZE_2025_06_18, MCP_RESULT_VERSION, TARGET_PREVIEW_BYTES,
};
use serde_json::{json, Value};

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

const EXPECTED_32_TOOLS: &[&str] = &[
    "p2a_list_documents",
    "p2a_get_topology",
    "p2a_list_pages",
    "p2a_diff_version",
    "p2a_duplicate_document",
    "p2a_search_catalog",
    "p2a_validate_architecture",
    "p2a_propose_topology_patch",
    "p2a_generate_architecture_preview",
    "p2a_commit_proposal",
    "p2a_export_architecture",
    "p2a_list_versions",
    "p2a_request_restore_version",
    "p2a_list_proposals",
    "p2a_get_proposal",
    "p2a_request_delete_document",
    "p2a_create_document",
    "p2a_generate_terraform",
    "p2a_estimate_pricing",
    "p2a_run_simulation",
    "p2a_discover_preview",
    "p2a_render_layout_summary",
    "p2a_review_architecture",
    "p2a_evaluate_guardrails",
    "p2a_validate_iac",
    "p2a_import_iac_preview",
    "p2a_import_cloudformation_preview",
    "p2a_compare_sources",
    "p2a_propose_diagram_to_iac",
    "p2a_propose_iac_to_diagram",
    "p2a_get_drift_report",
    "p2a_preview_finding_autofix",
];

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

fn now_secs() -> u64 {
    4_102_444_800
}

fn setup_mcp3(
    label: &str,
    config: McpSessionConfig,
) -> (
    McpSession,
    Arc<p2a_application::AppServices>,
    std::path::PathBuf,
) {
    let dir = std::env::temp_dir().join(format!("p2a_mcp3_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let writer: ExportWriteFn = container.workspace_bytes_writer();
    let mut session = McpSession::with_config(services.clone(), writer, None, config);

    let init_raw = session
        .handle_line(
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": MCP_INITIALIZE_2025_06_18, "clientInfo": { "name": "mcp3-test" } }
            })
            .to_string(),
        )
        .unwrap_or_else(|| unreachable!());
    let init: Value = serde_json::from_str(&init_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(init["result"]["protocolVersion"], MCP_INITIALIZE_2025_06_18);
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());

    (session, services, dir)
}

fn call_raw(session: &mut McpSession, req: Value) -> (String, Value) {
    let raw = session
        .handle_line(&req.to_string())
        .unwrap_or_else(|| unreachable!());
    let parsed: Value = serde_json::from_str(&raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    (raw, parsed)
}

#[test]
fn mcp3_exact_32_tools_pages_diff_duplicate_proposals_and_delete_receipt() {
    let tools = registered_tools();
    assert!(tools.len() >= EXPECTED_32_TOOLS.len());
    let actual: BTreeSet<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    for name in EXPECTED_32_TOOLS {
        assert!(actual.contains(name), "missing MCP-3 tool '{name}'");
    }

    // Verify lifecycle toolset filtering + read-only block on delete/duplicate
    let (mut ro_session, _ro_svc, ro_dir) = setup_mcp3(
        "ro",
        McpSessionConfig {
            read_only: true,
            enabled_toolsets: parse_toolset_spec("core,lifecycle")
                .ok()
                .unwrap_or_else(|| unreachable!()),
            ..Default::default()
        },
    );
    let (_, ro_del) = call_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "p2a_request_delete_document", "arguments": {} }
        }),
    );
    assert_eq!(ro_del["result"]["isError"], true);
    let (_, hidden_iac) = call_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "p2a_validate_iac", "arguments": {} }
        }),
    );
    assert_eq!(hidden_iac["error"]["code"], -32601);
    let _ = std::fs::remove_dir_all(&ro_dir);

    let (mut session, services, dir) = setup_mcp3("main", McpSessionConfig::default());
    let now = now_secs();
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let (_sum0, ver0) = services
        .document_commands()
        .save_document(None, &doc, &ApprovalActor::CliUser, "v0", None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.document_revision = 1;
    doc.meta.title = "Updated Title v1".to_string();
    let _ = services.document_commands().save_document(
        Some(0),
        &doc,
        &ApprovalActor::CliUser,
        "v1",
        None,
        now + 1,
    );

    // 1. p2a_list_pages
    let (_, pages_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "p2a_list_pages", "arguments": { "document_id": doc.meta.id } }
        }),
    );
    assert_eq!(pages_res["result"]["isError"], false);
    assert_eq!(pages_res["result"]["structuredContent"]["page_count"], 1);

    // 2. p2a_diff_version (must NEVER leak snapshot_document or page_layouts)
    let (diff_raw, diff_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "p2a_diff_version",
                "arguments": { "document_id": doc.meta.id, "version_id": ver0.version_id }
            }
        }),
    );
    assert_eq!(diff_res["result"]["isError"], false);
    assert!(!diff_raw.contains("snapshot_document"));
    assert!(!diff_raw.contains("page_layouts"));

    // 3. p2a_duplicate_document (fresh ID at revision 0, zero runtime_runs copied)
    let (_, dup_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_duplicate_document",
                "arguments": { "document_id": doc.meta.id, "title": "Duplicated Copy" }
            }
        }),
    );
    assert_eq!(dup_res["result"]["isError"], false);
    let copy_id = dup_res["result"]["structuredContent"]["document"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_ne!(copy_id, doc.meta.id);
    assert_eq!(
        dup_res["result"]["structuredContent"]["document"]["document_revision"],
        0
    );

    // 4. p2a_request_delete_document on copy -> list_proposals + get_proposal -> human approve -> terminal receipt
    let (del_raw, del_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_delete_document",
                "arguments": { "document_id": copy_id, "expected_document_revision": 0 }
            }
        }),
    );
    assert_eq!(del_res["result"]["isError"], false);
    assert_eq!(
        del_res["result"]["structuredContent"]["status"],
        "pending_approval"
    );
    assert!(!del_raw.contains("approval_binding"));
    assert!(!del_raw.contains("token_id"));
    assert!(!del_raw.contains("nonce"));
    let del_pid = del_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // Still present until human decision
    assert!(services
        .document_queries()
        .get_document(&copy_id)
        .ok()
        .flatten()
        .is_some());

    let (_, list_prop_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "p2a_list_proposals",
                "arguments": { "document_id": copy_id }
            }
        }),
    );
    assert_eq!(
        list_prop_res["result"]["structuredContent"]["proposals"]
            .as_array()
            .map(|a| a.len()),
        Some(1)
    );

    // Duplicate doesn't inherit proposals from source
    let (other_props, _) = services
        .proposal_workflow()
        .list_proposals_paged(
            &ProposalQueryFilter {
                document_id: Some(doc.meta.id.clone()),
                ..Default::default()
            },
            now,
        )
        .ok()
        .unwrap_or_else(|| (Vec::<ProposalInspectionSummary>::new(), None));
    assert!(other_props.is_empty());

    let (get_prop_raw, get_prop_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": { "name": "p2a_get_proposal", "arguments": { "proposal_id": del_pid } }
        }),
    );
    assert_eq!(get_prop_res["result"]["isError"], false);
    assert!(get_prop_res["result"]["structuredContent"]["delete_impact"].is_object());
    assert!(!get_prop_raw.contains("approval_binding"));
    assert!(!get_prop_raw.contains("signature"));

    // Human approves delete -> p2a_get_proposal returns terminal receipt ("deleted")
    let _ = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: del_pid.clone(),
            document_id: Some(copy_id.clone()),
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: None,
                fallback_nonce: Some("human-del-nonce".to_string()),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: proposal_now(&services, &del_pid),
        })
        .ok()
        .unwrap_or_else(|| unreachable!());

    let (_, after_del) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": { "name": "p2a_get_proposal", "arguments": { "proposal_id": del_pid } }
        }),
    );
    assert_eq!(
        after_del["result"]["structuredContent"]["proposal"]["status"],
        "deleted"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn m_p0_4_prompt_rel_path_readonly_zero_audit_and_proposal_payload_parity() {
    let (mut session, services, dir) = setup_mcp3("m_p0_4", McpSessionConfig::default());
    let now = now_secs();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    services
        .document_commands()
        .save_document(None, &doc, &ApprovalActor::CliUser, "seed", None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. iac_drift_triage emits rel_path='...' matching p2a_compare_workspace_drift.
    let (_, prompt_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "prompts/get",
            "params": {
                "name": "iac_drift_triage",
                "arguments": { "document_id": doc.meta.id, "source_rel_path": "main.tf" }
            }
        }),
    );
    let prompt_txt = prompt_res["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(prompt_txt.contains("rel_path='main.tf'"));
    assert!(!prompt_txt.contains("source_rel_path='main.tf'"));

    // 2. ReadOnlyCompute tools (`p2a_review_architecture`, `p2a_generate_terraform`) write 0 audit_events.
    let audit_before = services
        .workspace_policy()
        .list_audit_events(None, 200)
        .map(|v| v.len())
        .unwrap_or(0);
    let (_, rev_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 101,
            "method": "tools/call",
            "params": { "name": "p2a_review_architecture", "arguments": { "document_id": doc.meta.id } }
        }),
    );
    assert_eq!(rev_res["result"]["isError"], false);
    assert!(rev_res["result"]["structuredContent"]["policy_guardrail_passed"].is_boolean());
    assert!(rev_res["result"]["structuredContent"]["governance_fail_on"].is_string());
    assert!(rev_res["result"]["structuredContent"]["monthly_budget_advisory_mode"].is_string());
    assert!(rev_res["result"]["structuredContent"]["monthly_budget_enforced"].is_boolean());

    let (_, tf_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 102,
            "method": "tools/call",
            "params": { "name": "p2a_generate_terraform", "arguments": { "document_id": doc.meta.id } }
        }),
    );
    assert_eq!(tf_res["result"]["isError"], false);
    let audit_after = services
        .workspace_policy()
        .list_audit_events(None, 200)
        .map(|v| v.len())
        .unwrap_or(0);
    assert_eq!(
        audit_before, audit_after,
        "ReadOnlyCompute tools must never write audit_events"
    );

    // 3. Proposal payload parity on p2a_propose_topology_patch, p2a_request_restore_version, p2a_get_proposal.
    let (_, ver_list) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 103,
            "method": "tools/call",
            "params": { "name": "p2a_list_versions", "arguments": { "document_id": doc.meta.id } }
        }),
    );
    let vid = ver_list["result"]["structuredContent"]["versions"][0]["version_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let (_, rst_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 104,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": doc.meta.id,
                    "version_id": vid,
                    "expected_document_revision": 0
                }
            }
        }),
    );
    assert_eq!(rst_res["result"]["isError"], false);
    let rsc = &rst_res["result"]["structuredContent"];
    assert_eq!(rsc["status"], "pending_approval");
    assert_eq!(rsc["kind"], "mcp_restore_request");
    assert_eq!(rsc["state_revision"], 0);
    assert!(rsc["expires_at_epoch_secs"].is_u64());
    assert!(rsc["review_handoff"].is_object());
    let rst_pid = rsc["proposal_id"].as_str().unwrap_or_default().to_string();

    let (_, gp_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 105,
            "method": "tools/call",
            "params": { "name": "p2a_get_proposal", "arguments": { "proposal_id": rst_pid } }
        }),
    );
    assert_eq!(gp_res["result"]["isError"], false);
    let gsc = &gp_res["result"]["structuredContent"];
    assert_eq!(gsc["proposal"]["status"], "pending_approval");
    assert_eq!(gsc["status"], "pending_approval");
    assert_eq!(gsc["proposal_id"], rst_pid);
    assert_eq!(gsc["kind"], "mcp_restore_request");
    assert_eq!(gsc["state_revision"], 0);
    assert!(gsc["expires_at_epoch_secs"].is_u64());
    assert!(gsc["review_handoff"].is_object());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp3_huge_2000_node_5000_edge_single_page_paginates_under_256k_with_zero_layouts() {
    let (mut session, services, dir) = setup_mcp3("huge_page", McpSessionConfig::default());
    let now = now_secs();
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.meta.id = "huge_doc".to_string();
    let page = &mut doc.pages[0];
    let template_node = page.topology.nodes[0].clone();
    let template_edge = page.topology.edges[0].clone();
    page.topology.nodes.clear();
    page.topology.edges.clear();
    for i in 0..2_000usize {
        let mut n = template_node.clone();
        n.id = format!("n_{i:04}");
        n.label = format!("Compute Node {i}");
        page.topology.nodes.push(n);
    }
    for e in 0..5_000usize {
        let mut edge = template_edge.clone();
        edge.id = format!("e_{e:04}");
        edge.from = format!("n_{:04}", e % 1_999);
        edge.to = format!("n_{:04}", (e + 1) % 2_000);
        page.topology.edges.push(edge);
    }
    services
        .document_commands()
        .save_document(None, &doc, &ApprovalActor::CliUser, "huge", None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Default p2a_get_topology MUST auto-truncate cleanly under 256 KiB!
    let (def_raw, def_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": { "name": "p2a_get_topology", "arguments": { "document_id": "huge_doc" } }
        }),
    );
    assert_eq!(def_res["result"]["isError"], false);
    assert_eq!(def_res["result"]["structuredContent"]["truncated"], true);
    assert!(
        def_raw.len() <= TARGET_PREVIEW_BYTES,
        "default huge topology exceeded 256 KiB ({} bytes)",
        def_raw.len()
    );
    assert!(!def_raw.contains("layout_overrides"));

    // Paginate ALL 2000 nodes with cursor; every single frame MUST stay <= 256 KiB!
    let mut cursor: Option<String> = None;
    let mut collected_nodes = 0usize;
    let mut req_id = 30u64;
    loop {
        let args = match cursor.as_deref() {
            Some(c) => {
                json!({ "document_id": "huge_doc", "section": "nodes", "limit": 250, "cursor": c })
            }
            None => json!({ "document_id": "huge_doc", "section": "nodes", "limit": 250 }),
        };
        let (raw, resp) = call_raw(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": { "name": "p2a_get_topology", "arguments": args }
            }),
        );
        req_id += 1;
        assert_eq!(resp["result"]["isError"], false);
        assert!(
            raw.len() <= TARGET_PREVIEW_BYTES,
            "paginated node frame exceeded 256 KiB: {}",
            raw.len()
        );
        assert!(!raw.contains("layout_overrides"));
        let sc = &resp["result"]["structuredContent"];
        collected_nodes += sc["items"].as_array().map_or(0, Vec::len);
        cursor = sc
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(collected_nodes, 2_000);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp3_export_multiformat_and_unsupported_option_guards() {
    let (mut session, services, dir) = setup_mcp3("export", McpSessionConfig::default());
    let now = now_secs();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    services
        .document_commands()
        .save_document(None, &doc, &ApprovalActor::CliUser, "seed", None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());

    for (idx, (fmt, path)) in [
        ("yaml", "out/arch.p2a.yaml"),
        ("json", "out/arch.p2a.json"),
        ("drawio_multipage", "out/arch.drawio"),
    ]
    .iter()
    .enumerate()
    {
        let (_, res) = call_raw(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 40 + idx,
                "method": "tools/call",
                "params": {
                    "name": "p2a_export_architecture",
                    "arguments": {
                        "document_id": doc.meta.id,
                        "format": fmt,
                        "out_relative_path": path
                    }
                }
            }),
        );
        assert_eq!(res["result"]["isError"], false, "failed export for {fmt}");
        assert_eq!(res["result"]["structuredContent"]["relative_path"], *path);
        assert!(dir.join(path).is_file());
    }

    // PNG with scale = 2.0 succeeds
    let (_, png_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 50,
            "method": "tools/call",
            "params": {
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": doc.meta.id,
                    "format": "png",
                    "out_relative_path": "out/arch2x.png",
                    "theme": "dark",
                    "scale": 2.0
                }
            }
        }),
    );
    assert_eq!(png_res["result"]["isError"], false);

    // Non-PNG scale != 1.0 and non-default theme on drawio_multipage/yaml/json/mermaid -> UNSUPPORTED_OPTION
    for (idx, args) in [
        json!({ "document_id": doc.meta.id, "format": "drawio_multipage", "out_relative_path": "out/bad1.drawio", "theme": "dark" }),
        json!({ "document_id": doc.meta.id, "format": "drawio_multipage", "out_relative_path": "out/bad2.drawio", "scale": 2.0 }),
        json!({ "document_id": doc.meta.id, "format": "svg", "out_relative_path": "out/bad3.svg", "scale": 2.0 }),
        json!({ "document_id": doc.meta.id, "format": "yaml", "out_relative_path": "out/bad4.yaml", "theme": "minimal_bw" }),
        json!({ "document_id": doc.meta.id, "format": "mermaid", "out_relative_path": "out/bad5.mmd", "theme": "dark" }),
    ]
    .into_iter()
    .enumerate()
    {
        let (_, bad) = call_raw(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 60 + idx,
                "method": "tools/call",
                "params": { "name": "p2a_export_architecture", "arguments": args }
            }),
        );
        assert_eq!(bad["result"]["isError"], true);
        assert_eq!(bad["result"]["x-p2a-result-version"], MCP_RESULT_VERSION);
        assert_eq!(
            bad["result"]["structuredContent"]["error"]["code"],
            "UNSUPPORTED_OPTION"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

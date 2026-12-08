//! Comprehensive `MCP-4` contract tests (35 tools, ask/edit/models, secret sentinel redaction,
//! manual pin preservation on AI edit, model URL sanitization, and durable preview persistence).

use std::collections::BTreeSet;
use std::sync::Arc;

use p2a_application::{DecideProposalCasRequest, McpProposalDecision, SaveModelProfileRequest};
use p2a_infrastructure::AppContainer;
use p2a_ports::ApprovalActor;
use p2a_schema::layout::NodeLayoutOverride;
use p2a_schema::parse_yaml;
use prompt2aws_mcp::{
    parse_toolset_spec, protocol::budget::sanitize_model_url, registered_tools,
    registered_tools_for, ExportWriteFn, McpSession, McpSessionConfig, MCP_PROTOCOL_VERSION,
};
use serde_json::{json, Value};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

const EXPECTED_35_TOOLS: &[&str] = &[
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
    "p2a_ask_architecture",
    "p2a_propose_ai_edit",
    "p2a_list_model_profiles",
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

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

fn setup_mcp4(
    label: &str,
    config: McpSessionConfig,
) -> (
    McpSession,
    Arc<p2a_application::AppServices>,
    std::path::PathBuf,
) {
    let dir = std::env::temp_dir().join(format!("p2a_mcp4_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let mut session = McpSession::with_config(services.clone(), writer, None, config);
    let init_raw = session
        .handle_line(
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": MCP_PROTOCOL_VERSION, "clientInfo": { "name": "mcp4-test" } }
            })
            .to_string(),
        )
        .unwrap_or_else(|| unreachable!());
    let init: Value = serde_json::from_str(&init_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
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
fn mcp4_exact_35_tools_ai_toolset_and_readonly_policy() {
    let tools = registered_tools();
    assert!(tools.len() >= EXPECTED_35_TOOLS.len());
    let actual: BTreeSet<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    for name in EXPECTED_35_TOOLS {
        assert!(actual.contains(name), "missing MCP-4 tool '{name}'");
    }

    let ai_only = parse_toolset_spec("ai")
        .ok()
        .unwrap_or_else(|| unreachable!());
    let ai_names: BTreeSet<String> = registered_tools_for(&ai_only)
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(
        ai_names,
        [
            "p2a_generate_architecture_preview",
            "p2a_ask_architecture",
            "p2a_propose_ai_edit",
            "p2a_list_model_profiles"
        ]
        .into_iter()
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
    );

    let (mut ro_session, services, dir) = setup_mcp4(
        "ro",
        McpSessionConfig {
            read_only: true,
            enabled_toolsets: parse_toolset_spec("all")
                .ok()
                .unwrap_or_else(|| unreachable!()),
        },
    );
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let snap = services.catalog.snapshot();
    services
        .workspace()
        .save_document(
            None,
            &doc,
            &snap,
            &ApprovalActor::CliUser,
            "seed",
            None,
            services.approval_verifier.as_ref(),
            now_secs(),
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    // ask + list_model_profiles are allowed in --read-only
    let (_, models) = call_raw(
        &mut ro_session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "p2a_list_model_profiles", "arguments": {} } }),
    );
    assert_eq!(models["result"]["isError"], false);

    let (_, ask) = call_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_ask_architecture",
                "arguments": { "document_id": doc.meta.id, "question": "What components exist?", "provider": "mock" }
            }
        }),
    );
    assert_eq!(ask["result"]["isError"], false);
    assert_eq!(ask["result"]["structuredContent"]["read_only"], true);

    // Mutating preview tools & AI edit MUST be blocked pre-dispatch under --read-only!
    for (idx, tool_name) in [
        "p2a_propose_ai_edit",
        "p2a_discover_preview",
        "p2a_import_iac_preview",
        "p2a_import_cloudformation_preview",
        "p2a_compare_sources",
        "p2a_preview_finding_autofix",
    ]
    .iter()
    .enumerate()
    {
        let (_, blocked) = call_raw(
            &mut ro_session,
            json!({
                "jsonrpc": "2.0",
                "id": 10 + idx,
                "method": "tools/call",
                "params": { "name": tool_name, "arguments": {} }
            }),
        );
        assert_eq!(blocked["result"]["isError"], true);
        assert_eq!(
            blocked["result"]["structuredContent"]["error"]["code"],
            "READ_ONLY_MODE"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp4_ask_edit_pin_preservation_models_url_sanitization_and_secret_redaction() {
    let (mut session, services, dir) = setup_mcp4("ai_edit", McpSessionConfig::default());
    let now = now_secs();

    // Seed document with a pinned node coordinate override
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.pages[0].layout_overrides.nodes.insert(
        "cloudfront".to_string(),
        NodeLayoutOverride {
            x: Some(420.0),
            y: Some(120.0),
            w: Some(96.0),
            h: Some(96.0),
            pinned: true,
            ..Default::default()
        },
    );
    let snap = services.catalog.snapshot();
    services
        .workspace()
        .save_document(
            None,
            &doc,
            &snap,
            &ApprovalActor::CliUser,
            "seed",
            None,
            services.approval_verifier.as_ref(),
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert_eq!(
        sanitize_model_url("https://user:secretpass@api.example.com/v1?api_key=leak#frag"),
        "https://api.example.com/v1"
    );
    services
        .models
        .save_profile(
            SaveModelProfileRequest {
                id: Some("custom_ollama".to_string()),
                provider_preset: "custom".to_string(),
                protocol: "ollama".to_string(),
                model_id: "llama3.2".to_string(),
                api_key: Some("sk-proj-MCP4SECRETKEY9999999999999".to_string()),
                clear_api_key: false,
                base_url: Some("http://127.0.0.1:11434/v1?api_key=leak#frag".to_string()),
            },
            now * 1000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    let (models_raw, models_res) = call_raw(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "p2a_list_model_profiles", "arguments": {} } }),
    );
    assert_eq!(models_res["result"]["isError"], false);
    assert!(!models_raw.contains("MCP4SECRETKEY"));
    assert!(!models_raw.contains("secretpass"));
    assert!(!models_raw.contains("api_key=leak"));
    assert!(!models_raw.contains("#frag"));
    assert_eq!(
        models_res["result"]["structuredContent"]["profiles"][0]["base_url"],
        "http://127.0.0.1:11434/v1"
    );
    assert_eq!(
        models_res["result"]["structuredContent"]["profiles"][0]["configured"],
        true
    );

    // Ask architecture with secret sentinel -> answer redacted + zero doc mutation
    let (ask_raw, ask_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_ask_architecture",
                "arguments": {
                    "document_id": doc.meta.id,
                    "question": "Check security for AKIAIOSFODNN7EXAMPLE",
                    "provider": "mock"
                }
            }
        }),
    );
    assert_eq!(ask_res["result"]["isError"], false);
    assert!(!ask_raw.contains("AKIAIOSFODNN7EXAMPLE"));
    assert_eq!(
        services
            .workspace()
            .open_document(&doc.meta.id)
            .ok()
            .flatten()
            .map(|d| d.document_revision),
        Some(0)
    );

    // Propose AI edit -> persists pending_approval (`ai_edit`), strips nonce, preserves pin after commit!
    let (edit_raw, edit_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_ai_edit",
                "arguments": {
                    "document_id": doc.meta.id,
                    "prompt": "Add an SQS queue for async events (key AKIAIOSFODNN7EXAMPLE)",
                    "provider": "mock"
                }
            }
        }),
    );
    assert_eq!(edit_res["result"]["isError"], false);
    let sc = &edit_res["result"]["structuredContent"];
    assert_eq!(sc["status"], "pending_approval");
    assert_eq!(sc["proposal_subtype"], "ai_edit");
    assert!(!edit_raw.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!edit_raw.contains("\"nonce\""));
    assert!(!edit_raw.contains("token_nonce"));
    let edit_pid = sc["proposal_id"].as_str().unwrap_or_default().to_string();

    let _ = services
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: edit_pid.clone(),
            document_id: Some(doc.meta.id.clone()),
            decision: McpProposalDecision::MarkApproved {
                nonce: "human-ai-edit-nonce".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: now + 1,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());

    let (_, committed) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": doc.meta.id,
                    "proposal_id": edit_pid,
                    "expected_document_revision": 0
                }
            }
        }),
    );
    assert_eq!(committed["result"]["isError"], false);

    let updated = services
        .workspace()
        .open_document(&doc.meta.id)
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(updated.document_revision, 1);
    assert!(
        updated.pages[0]
            .layout_overrides
            .nodes
            .get("cloudfront")
            .is_some_and(|ov| ov.pinned),
        "manual layout pin MUST be preserved after AI edit commit"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp4_durable_proposal_persistence_on_preview_tools() {
    let (mut session, services, dir) = setup_mcp4("previews", McpSessionConfig::default());
    let now = now_secs();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let snap = services.catalog.snapshot();
    services
        .workspace()
        .save_document(
            None,
            &doc,
            &snap,
            &ApprovalActor::CliUser,
            "seed",
            None,
            services.approval_verifier.as_ref(),
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. p2a_import_iac_preview -> persists pre-doc draft (`import_iac`) -> inspect -> human approve -> commit
    let (iac_raw, iac_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "p2a_import_iac_preview",
                "arguments": {
                    "source_kind": "terraform",
                    "source_id": "mcp4_tf",
                    "content": "resource \"aws_s3_bucket\" \"logs\" { bucket = \"mcp4-bucket\" }"
                }
            }
        }),
    );
    assert_eq!(iac_res["result"]["isError"], false);
    assert_eq!(
        iac_res["result"]["structuredContent"]["proposal_subtype"],
        "import_iac"
    );
    assert_eq!(
        iac_res["result"]["structuredContent"]["status"],
        "pending_approval"
    );
    assert!(!iac_raw.contains("\"nonce\""));
    let iac_pid = iac_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let iac_doc_id = iac_res["result"]["structuredContent"]["preview"]["document"]["meta"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let _ = services
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: iac_pid.clone(),
            document_id: None,
            decision: McpProposalDecision::MarkApproved {
                nonce: "human-iac-nonce".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: now + 1,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());

    let (_, iac_commit) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": iac_doc_id,
                    "proposal_id": iac_pid,
                    "expected_document_revision": 0
                }
            }
        }),
    );
    assert_eq!(iac_commit["result"]["isError"], false);

    // 2. p2a_discover_preview -> persists durable proposal (`discovery_preview`)
    let (disc_raw, disc_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": { "target": "mock", "region": "us-east-1", "document_id": "mcp4_disc_draft" }
            }
        }),
    );
    assert_eq!(disc_res["result"]["isError"], false);
    assert_eq!(
        disc_res["result"]["structuredContent"]["proposal_subtype"],
        "discovery_preview"
    );
    assert!(!disc_raw.contains("\"nonce\""));
    let disc_pid = disc_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(services
        .get_proposal_summary(&disc_pid, None, now + 2)
        .is_ok());

    // 3. p2a_compare_sources -> persists `drift_sync` typed proposal when IaC->Diagram patch exists
    let (_, cmp_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_compare_sources",
                "arguments": {
                    "document_id": doc.meta.id,
                    "source_kind": "terraform",
                    "content": "resource \"aws_sqs_queue\" \"jobs\" { name = \"jobs\" }"
                }
            }
        }),
    );
    assert_eq!(cmp_res["result"]["isError"], false);
    assert_eq!(
        cmp_res["result"]["structuredContent"]["requires_approval"],
        true
    );

    // 4. p2a_preview_finding_autofix -> persists `autofix` proposal
    let (_, rev_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": { "name": "p2a_review_architecture", "arguments": { "document_id": doc.meta.id } }
        }),
    );
    let fid = rev_res["result"]["structuredContent"]["bundle"]["review"]["findings"]
        .as_array()
        .and_then(|arr| arr.iter().find(|f| f["autofix_available"] == true))
        .and_then(|f| f["finding_id"].as_str())
        .unwrap_or_default()
        .to_string();
    assert!(!fid.is_empty());
    let (_, af_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "p2a_preview_finding_autofix",
                "arguments": { "document_id": doc.meta.id, "finding_id": fid }
            }
        }),
    );
    assert_eq!(af_res["result"]["isError"], false);
    assert_eq!(
        af_res["result"]["structuredContent"]["proposal_subtype"],
        "autofix"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

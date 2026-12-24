//! `MCP-1` DB v6 typed 5-kind proposal wiring, create-only sample conflict, and pre-doc draft tests.

use std::sync::Arc;

use p2a_application::{
    AppServices, CreateDeleteRequestProposal, DecideProposalCasRequest,
    DriftCompareDirectionalRequest, DriftComparePathRequest, DriftSyncDirection,
    McpProposalDecision, McpProposalDecisionOutcome, ALL_PROPOSAL_KINDS,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::{ApprovalActor, ProposalQueryFilter};
use p2a_schema::{fingerprint_topology, parse_yaml};
use prompt2aws_mcp::{ExportWriteFn, McpSession, MCP_INITIALIZE_2025_06_18, MCP_RESULT_VERSION};
use serde_json::{json, Value};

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

fn setup_v6(label: &str) -> (McpSession, Arc<AppServices>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("p2a_mcp1_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let writer: ExportWriteFn = container.workspace_bytes_writer();
    let mut session = McpSession::new(Arc::clone(&services), writer);
    let _ = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": MCP_INITIALIZE_2025_06_18, "clientInfo": { "name": "mcp1-agent" } }
        }),
    );
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());
    (session, services, dir)
}

fn call(session: &mut McpSession, req: Value) -> Value {
    let raw = session
        .handle_line(&req.to_string())
        .unwrap_or_else(|| unreachable!());
    serde_json::from_str(&raw)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

fn now_secs() -> u64 {
    4_102_444_800
}

#[test]
fn mcp1_create_only_sample_conflicts_on_duplicate_id() {
    let (mut session, _services, dir) = setup_v6("create_only");
    let first = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_create_document",
                "arguments": { "document_id": "unique_doc", "sample_id": "blank" }
            }
        }),
    );
    assert_eq!(first["result"]["isError"], false);
    assert_eq!(first["result"]["structuredContent"]["status"], "created");

    let dup = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_create_document",
                "arguments": { "document_id": "unique_doc", "sample_id": "ha_three_tier" }
            }
        }),
    );
    assert_eq!(dup["result"]["isError"], true);
    assert_eq!(dup["result"]["x-p2a-result-version"], MCP_RESULT_VERSION);
    assert_eq!(
        dup["result"]["structuredContent"]["error"]["legacy_rpc_code"],
        -32009
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp1_five_kind_lifecycle_pre_doc_draft_and_delete_receipt() {
    let (mut session, services, dir) = setup_v6("five_kinds");
    let now = now_secs();

    // Seed an existing document for patch/restore/delete/drift tests.
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let topo_fp = fingerprint_topology(&doc).ok().unwrap_or_default();
    let (_sum, ver0) = services
        .document_commands()
        .save_document(None, &doc, &ApprovalActor::CliUser, "seed", None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Kind #1 (`mcp_proposal` / `topology_patch`): propose -> human MarkApproved -> MCP commit WITHOUT passing approval_token_id!
    let patch_json = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": topo_fp,
        "summary": "Add SQS via MCP-1",
        "source": { "actor": { "mcp_agent": "mcp1-agent" }, "request_id": "m1-1" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "m1_sqs",
                "kind": "service",
                "label": "M1 Queue",
                "parent": "aws_cloud",
                "catalog_ref": {
                    "catalog_id": "aws-icons",
                    "entry_id": "service:application-integration:amazon-simple-queue-service",
                    "kind": "service",
                    "category": "application-integration",
                    "slug": "amazon-simple-queue-service"
                }
            }
        }]
    })
    .to_string();
    let prop_resp = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "p2a_propose_topology_patch", "arguments": { "document_id": "golden_aws_workload_discovery", "patch_json": patch_json } }
        }),
    );
    assert_eq!(prop_resp["result"]["isError"], false);
    assert_eq!(
        prop_resp["result"]["structuredContent"]["proposal_subtype"],
        "topology_patch"
    );
    let prop_id = prop_resp["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let summary_1 = services
        .proposal_workflow()
        .get_proposal_summary(&prop_id, None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(summary_1.kind, "mcp_proposal");
    assert_eq!(
        summary_1.proposal_subtype.as_deref(),
        Some("topology_patch")
    );
    assert_eq!(
        summary_1.proposer_actor.as_deref(),
        Some("mcp-agent:mcp1-agent")
    );

    // Human-reviewer guard rejects McpAgent
    let guard_err = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: prop_id.clone(),
            document_id: None,
            decision: McpProposalDecision::MarkApproved {
                nonce: "bad-reviewer-nonce".to_string(),
            },
            reviewer_actor: ApprovalActor::McpAgent {
                client: "mcp1-agent".to_string(),
            },
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: proposal_now(&services, &prop_id),
        });
    assert!(guard_err.is_err());

    let marked = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: prop_id.clone(),
            document_id: None,
            decision: McpProposalDecision::MarkApproved {
                nonce: "human-nonce-1".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: proposal_now(&services, &prop_id),
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(matches!(
        marked,
        McpProposalDecisionOutcome::MarkedApproved { .. }
    ));

    // Commit via MCP WITHOUT passing approval_token_id (server-side binding resolves cleanly).
    let committed = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "proposal_id": prop_id,
                    "expected_document_revision": 0
                }
            }
        }),
    );
    assert_eq!(committed["result"]["isError"], false);
    assert_eq!(committed["result"]["structuredContent"]["committed"], true);

    // 2. Kind #2 (`long_spec_preview` pre-document draft): preview -> human MarkApproved -> MCP commit creates doc rev 0!
    let gen_resp = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_generate_architecture_preview",
                "arguments": { "prompt": "Build an S3 data lake", "document_id": "predoc_lake", "provider": "mock" }
            }
        }),
    );
    assert_eq!(gen_resp["result"]["isError"], false);
    let gen_pid = gen_resp["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let gen_sum = services
        .proposal_workflow()
        .get_proposal_summary(&gen_pid, None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(gen_sum.kind, "long_spec_preview");
    assert!(gen_sum.is_pre_document_draft);
    assert_eq!(
        gen_sum.proposer_actor.as_deref(),
        Some("mcp-agent:mcp1-agent")
    );

    let _ = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: gen_pid.clone(),
            document_id: None,
            decision: McpProposalDecision::MarkApproved {
                nonce: "human-nonce-predoc".to_string(),
            },
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: proposal_now(&services, &gen_pid),
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    let gen_commit = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "predoc_lake",
                    "proposal_id": gen_pid,
                    "expected_document_revision": 0
                }
            }
        }),
    );
    assert_eq!(gen_commit["result"]["isError"], false);
    assert_eq!(
        gen_commit["result"]["structuredContent"]["document"]["document_revision"],
        0
    );

    // 3. Kind #3 (`mcp_restore_request`): bogus version_id MUST fail BEFORE persisting pending!
    let bad_rst = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "version_id": "ver_does_not_exist",
                    "expected_document_revision": 1
                }
            }
        }),
    );
    assert_eq!(bad_rst["result"]["isError"], true);
    assert_eq!(
        bad_rst["result"]["structuredContent"]["error"]["code"],
        "VERSION_NOT_FOUND"
    );

    let ok_rst = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "version_id": ver0.version_id,
                    "expected_document_revision": 1
                }
            }
        }),
    );
    assert_eq!(ok_rst["result"]["isError"], false);
    let rst_pid = ok_rst["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let rst_sum = services
        .proposal_workflow()
        .get_proposal_summary(&rst_pid, None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rst_sum.kind, "mcp_restore_request");

    // 4. Kind #4 (`drift_sync_proposal`) & Kind #5 (`mcp_delete_request` + terminal receipt surviving cascade)
    let tf_path = dir.join("infra.tf");
    assert!(std::fs::write(
        &tf_path,
        "resource \"aws_s3_bucket\" \"logs\" { bucket = \"b\" }"
    )
    .is_ok());
    let drift_out = services
        .governance_drift()
        .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
            base: DriftComparePathRequest {
                document_id: "golden_aws_workload_discovery".to_string(),
                rel_path: "infra.tf".to_string(),
                source_kind: Some("terraform".to_string()),
                policy: None,
                actor: ApprovalActor::McpAgent {
                    client: "mcp1-agent".to_string(),
                },
                nonce: "drift-nonce-123456".to_string(),
                now_epoch_secs: now,
                page_id: None,
            },
            direction: Some(DriftSyncDirection::IacToDiagram),
            target_rel_path: None,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());

    let del_rec = services
        .proposal_workflow()
        .create_delete_request_proposal(CreateDeleteRequestProposal {
            proposal_id: "prop_del_m1".to_string(),
            document_id: "golden_aws_workload_discovery".to_string(),
            expected_revision: 1,
            proposer_actor: ApprovalActor::McpAgent {
                client: "mcp1-agent".to_string(),
            },
            approval_binding: None,
            created_at_epoch_secs: now,
            ttl_secs: 900,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Verify all 5 kinds are queryable via list_proposals_paged
    let (all_items, _) = services
        .proposal_workflow()
        .list_proposals_paged(
            &ProposalQueryFilter {
                document_id: None,
                kinds: Some(
                    ALL_PROPOSAL_KINDS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                ),
                statuses: None,
                include_terminal: true,
                include_receipts: true,
                cursor: None,
                limit: 50,
            },
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let seen_kinds: std::collections::BTreeSet<String> =
        all_items.into_iter().map(|i| i.kind).collect();
    assert!(seen_kinds.contains("mcp_proposal"));
    assert!(seen_kinds.contains("long_spec_preview"));
    assert!(seen_kinds.contains("mcp_restore_request"));
    assert!(seen_kinds.contains("drift_sync_proposal"));
    assert!(seen_kinds.contains("mcp_delete_request"));
    assert!(!drift_out.proposal_id.is_empty());

    // Approve and execute delete -> terminal receipt survives cascade!
    let _ = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: del_rec.run_id.clone(),
            document_id: Some("golden_aws_workload_discovery".to_string()),
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: None,
                fallback_nonce: Some("del-human-nonce".to_string()),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(1),
            expected_state_revision: Some(0),
            now_epoch_secs: proposal_now(&services, &del_rec.run_id),
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    let after_del = services
        .proposal_workflow()
        .get_proposal_summary(&del_rec.run_id, None, now)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(after_del.status, "deleted");

    // McpAgent cannot perform destructive save_document without a valid human-signed ApprovalToken.
    let mut doc_m = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc_m.meta.id = "mcp_save_guard_doc".to_string();
    services
        .document_commands()
        .save_document(None, &doc_m, &ApprovalActor::CliUser, "seed", None, now + 1)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut destructive_m = doc_m.clone();
    destructive_m.document_revision = 1;
    let drop_id = destructive_m.pages[0].topology.nodes[0].id.clone();
    destructive_m.pages[0]
        .topology
        .nodes
        .retain(|n| n.id != drop_id);
    destructive_m.pages[0]
        .topology
        .edges
        .retain(|e| e.from != drop_id && e.to != drop_id);
    let mcp_destructive = services.document_commands().save_document(
        Some(0),
        &destructive_m,
        &ApprovalActor::McpAgent {
            client: "cursor".to_string(),
        },
        "destructive mcp attempt",
        None,
        now + 2,
    );
    assert_eq!(
        mcp_destructive.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

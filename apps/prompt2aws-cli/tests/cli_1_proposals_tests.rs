//! `CLI-1` integration tests for `prompt2aws proposals list|show|approve|reject` across
//! all 5 proposal kinds, `--mark-only`, non-TTY exit `4`, stale revision exit `3`, pre-doc
//! draft create, and post-delete durable terminal receipts.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::{
    CommitHumanApprovedProposalRequest, CreateDeleteRequestProposal, CreateRestoreRequestProposal,
    CreateTypedMcpProposalRequest, DriftCompareDirectionalRequest, DriftComparePathRequest,
    DriftSyncDirection, ProposalSubtype, WorkspaceDocumentService,
};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::{ApprovalAction, ApprovalActor, DocumentRepository, RuntimeRunRecord};
use p2a_schema::{fingerprint_topology, parse_yaml};
use serde_json::Value;

fn fixture_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(rel)
}

fn temp_ws(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("p2a_cli1_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    assert!(fs::create_dir_all(&dir).is_ok());
    dir
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

#[test]
fn cli1_proposals_five_kinds_mark_only_cas_and_delete_receipt() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("all_kinds");
    let empty_ws = temp_ws("empty");
    let db_path = ws.join(".prompt2aws").join("prompt2aws.sqlite");

    // 1. Empty workspace `proposals list --json` returns empty items with ZERO writes.
    let empty_list = Command::new(bin)
        .args(["--workspace"])
        .arg(&empty_ws)
        .args(["proposals", "list", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        empty_list.status.success(),
        "empty list failed: {}",
        String::from_utf8_lossy(&empty_list.stderr)
    );
    let empty_json: Value = serde_json::from_slice(&empty_list.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(empty_json["count"], 0);
    assert!(!empty_ws.join(".prompt2aws").exists());

    // Seed workspace DB v6 with a live doc + version v0 + all 5 proposal kinds.
    let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: ws.clone(),
        db_path: db_path.clone(),
        ..Default::default()
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());

    let mut doc = parse_yaml(
        &fs::read_to_string(&golden)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    doc.meta.id = "cli1-doc".to_string();
    doc.document_revision = 0;
    let now = now_secs();
    assert!(
        DocumentRepository::save_document(container.services.docs.as_ref(), None, &doc, now)
            .is_ok()
    );
    let v0 = container
        .services
        .versions
        .create_version(&doc, None, "cli-user", "initial v0", now)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let fp = fingerprint_topology(&doc)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Kind 1: `mcp_proposal` (topology_patch) with MCP-bound approval_binding
    let mut patched_doc = doc.clone();
    patched_doc.meta.title = "Patched by MCP".to_string();
    let mcp_actor = ApprovalActor::McpAgent {
        client: "claude".to_string(),
    };
    let mcp_binding = WorkspaceDocumentService::issue_signed_action_token(
        "prop_patch_1",
        ApprovalAction::CommitAiProposal,
        mcp_actor.clone(),
        "cli1-doc",
        0,
        &fp,
        now,
        900,
        "bind_nonce_1".to_string(),
        container.services.approval_verifier.as_ref(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(container
        .services
        .runtime_runs
        .create_typed_mcp_proposal(CreateTypedMcpProposalRequest {
            proposal_id: "prop_patch_1".to_string(),
            document_id: "cli1-doc".to_string(),
            subtype: ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_document_revision: 0,
            base_topology_fingerprint: fp.clone(),
            proposer_actor: mcp_actor,
            proposed_document: patched_doc.clone(),
            diff: serde_json::json!({ "patch_summary": "Update title" }),
            approval_binding: Some(mcp_binding),
            engine_version: "0.1.0".to_string(),
            created_at_epoch_secs: now,
            ttl_secs: 900,
        })
        .is_ok());

    // Kind 2: `long_spec_preview` pre-doc draft
    let mut draft_doc = doc.clone();
    draft_doc.meta.id = "cli1-predoc".to_string();
    draft_doc.document_revision = 0;
    let draft_fp = fingerprint_topology(&draft_doc)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let predoc_run = RuntimeRunRecord {
        run_id: "prop_gen_1".to_string(),
        document_id: "cli1-predoc".to_string(),
        kind: "long_spec_preview".to_string(),
        document_revision: 0,
        fingerprint: draft_fp,
        engine_version: "0.1.0".to_string(),
        status: "pending_approval".to_string(),
        artifact: serde_json::json!({
            "schema_version": 2,
            "proposer_actor": "mcp-agent:claude",
            "preview": {
                "proposed_document": draft_doc,
                "diff": { "patch_summary": "Generate new pre-doc architecture" }
            }
        }),
        created_at_epoch_secs: now + 1,
        expires_at_epoch_secs: Some(now + 900),
    };
    assert!(container
        .services
        .runtime_runs
        .save_run(&predoc_run)
        .is_ok());

    // Kind 3: `mcp_restore_request`
    assert!(container
        .services
        .runtime_runs
        .create_restore_request_proposal(CreateRestoreRequestProposal {
            proposal_id: "prop_restore_1".to_string(),
            document_id: "cli1-doc".to_string(),
            version_id: v0.version_id.clone(),
            expected_revision: 0,
            proposer_actor: ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            approval_binding: None,
            created_at_epoch_secs: now + 2,
            ttl_secs: 900,
        })
        .is_ok());

    // Kind 4: `mcp_delete_request`
    assert!(container
        .services
        .runtime_runs
        .create_delete_request_proposal(CreateDeleteRequestProposal {
            proposal_id: "prop_delete_1".to_string(),
            document_id: "cli1-doc".to_string(),
            expected_revision: 0,
            proposer_actor: ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            approval_binding: None,
            created_at_epoch_secs: now + 3,
            ttl_secs: 900,
        })
        .is_ok());

    // Kind 5: `drift_sync_proposal` (`iac_to_diagram`)
    assert!(fs::write(
        ws.join("main.tf"),
        "resource \"aws_s3_bucket\" \"logs\" {\n  bucket = \"cli1-logs\"\n}\n"
    )
    .is_ok());
    let drift_out = container
        .services
        .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
            base: DriftComparePathRequest {
                document_id: "cli1-doc".to_string(),
                rel_path: "main.tf".to_string(),
                source_kind: Some("terraform".to_string()),
                policy: None,
                actor: ApprovalActor::McpAgent {
                    client: "claude".to_string(),
                },
                nonce: "nonce_drift_cli1".to_string(),
                now_epoch_secs: now + 4,
            },
            direction: Some(DriftSyncDirection::IacToDiagram),
            target_rel_path: Some("main.tf".to_string()),
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    let drift_pid = drift_out.proposal_id.clone();

    // 2. `proposals list --json` lists all 5 proposals and leaks ZERO tokens/nonces.
    let list_all = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["proposals", "list", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        list_all.status.success(),
        "list failed: {}",
        String::from_utf8_lossy(&list_all.stderr)
    );
    let list_str = String::from_utf8_lossy(&list_all.stdout);
    assert!(!list_str.contains("approval_token"));
    assert!(!list_str.contains("approval_binding"));
    assert!(!list_str.contains("token_nonce"));
    let list_json: Value = serde_json::from_slice(&list_all.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(list_json["count"], 5);

    // 3. `proposals show` across kinds (delete impact, drift info, restore info, pre-doc).
    for pid in [
        "prop_patch_1",
        "prop_gen_1",
        "prop_restore_1",
        "prop_delete_1",
        drift_pid.as_str(),
    ] {
        let show = Command::new(bin)
            .args(["--workspace"])
            .arg(&ws)
            .args(["proposals", "show", pid, "--json"])
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(
            show.status.success(),
            "show {pid} failed: {}",
            String::from_utf8_lossy(&show.stderr)
        );
        let s = String::from_utf8_lossy(&show.stdout);
        assert!(!s.contains("approval_binding"));
        assert!(!s.contains("approval_token"));
        assert!(!s.contains("token_nonce"));
    }

    // 4. Non-TTY `proposals approve` without `--yes` exits 4 and leaves state untouched.
    let no_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["proposals", "approve", "prop_patch_1"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(no_yes.status.code(), Some(4));

    // 5. Stale `--expected-revision 99 --yes` exits 3.
    let stale = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "proposals",
            "approve",
            "prop_patch_1",
            "--expected-revision",
            "99",
            "--yes",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale.status.code(), Some(3));

    // 6. `--mark-only --yes --json` approves without emitting token, then MCP commits it!
    let mark = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "proposals",
            "approve",
            "prop_patch_1",
            "--mark-only",
            "--yes",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        mark.status.success(),
        "mark-only failed: {}",
        String::from_utf8_lossy(&mark.stderr)
    );
    let mark_str = String::from_utf8_lossy(&mark.stdout);
    assert!(!mark_str.contains("approval_token"));
    let mark_json: Value = serde_json::from_slice(&mark.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mark_json["status"], "approved_by_human");

    let mcp_commit = container
        .services
        .runtime_runs
        .commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
            document_id: "cli1-doc".to_string(),
            proposal_id: "prop_patch_1".to_string(),
            expected_document_revision: 0,
            actor: ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            approval_token_id: None,
            now_epoch_secs: now + 5,
        });
    assert!(
        mcp_commit.is_ok(),
        "mcp commit after mark-only failed: {:?}",
        mcp_commit.err()
    );

    // 7. Approve pre-doc draft `prop_gen_1` -> creates `cli1-predoc` at rev 0!
    let gen_approve = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["proposals", "approve", "prop_gen_1", "--yes", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        gen_approve.status.success(),
        "pre-doc approve failed: {}",
        String::from_utf8_lossy(&gen_approve.stderr)
    );
    assert!(
        DocumentRepository::get_document(container.services.docs.as_ref(), "cli1-predoc")
            .ok()
            .flatten()
            .is_some()
    );

    // 8. Reject `prop_restore_1` -> visible with `--include-decided`.
    let rej = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["proposals", "reject", "prop_restore_1", "--yes", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(rej.status.success());

    // 9. Approve `prop_delete_1` (now doc is at rev 1, so expected_revision=0 on prop_delete_1 will fail
    //    with EditGateConflict -> exit 3! Let's verify stale delete detection first, then create fresh
    //    delete request at rev 1 and approve it -> verify terminal receipt survives cascade!).
    let stale_del = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["proposals", "approve", "prop_delete_1", "--yes"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale_del.status.code(), Some(3));

    assert!(container
        .services
        .runtime_runs
        .create_delete_request_proposal(CreateDeleteRequestProposal {
            proposal_id: "prop_delete_2".to_string(),
            document_id: "cli1-doc".to_string(),
            expected_revision: 1,
            proposer_actor: ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            approval_binding: None,
            created_at_epoch_secs: now + 6,
            ttl_secs: 900,
        })
        .is_ok());

    let del_ok = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["proposals", "approve", "prop_delete_2", "--yes", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        del_ok.status.success(),
        "delete approve failed: {}",
        String::from_utf8_lossy(&del_ok.stderr)
    );
    let receipt_show = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["proposals", "show", "prop_delete_2", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(receipt_show.status.success());
    let receipt_json: Value = serde_json::from_slice(&receipt_show.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(receipt_json["summary"]["status"], "deleted");

    drop(container);
    let _ = fs::remove_dir_all(&ws);
    let _ = fs::remove_dir_all(&empty_ws);
}

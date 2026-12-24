//! Shared Port Conformance Test Suite (`F-R17-11`, `ADR-023`).
//!
//! Runs a shared trait-level conformance harness over:
//! - `SqliteRepository` (`:memory:` and file-backed WAL DB) implementing `DocumentReadPort`,
//!   `DocumentWritePort`, `HistoryCursorPort`, `VersionSnapshotPort`, `AuditLogPort`,
//!   `RuntimeRunStore`, `ProposalLifecyclePort`, and `ProposalQueryPort`
//! - `WorkspaceProjectStore` implementing `WorkspaceIacReader` and `WorkspaceIacWriter`
//!
//! Verifies v6/v7 CAS revision conflict, `state_revision` increment, atomic receipt persistence
//! across document deletion (`ON DELETE CASCADE`), `apply_history_cursor_transition_atomic`,
//! proposal CAS + paged queries + retention purge, and `write_iac_files_atomic`
//! full staging + rollback on error.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

use p2a_persistence::{SqliteRepository, WorkspaceProjectStore};
use p2a_ports::{
    AuditEventRecord, AuditLogPort, DocumentHistoryCursor, DocumentReadPort, DocumentVersionRecord,
    DocumentWritePort, HistoryCursorPort, PortErrorCategory, ProposalLifecyclePort,
    ProposalQueryFilter, ProposalQueryPort, ProposalRecord, ProposalTerminalReceipt, RunCasSpec,
    RunStateCasUpdate, RuntimeRunStore, VersionSnapshotPort, WorkspaceIacReader,
    WorkspaceIacWriter, MAX_IAC_FILE_BYTES,
};
use p2a_schema::{canonicalize_document, parse_yaml, ArchitectureDocument};
use serde_json::json;

type TestResult = Result<(), Box<dyn Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!(
        "p2a_port_conf_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

fn sample_doc(doc_id: &str, rev: u64, title: &str) -> Result<ArchitectureDocument, Box<dyn Error>> {
    let mut doc = canonicalize_document(&parse_yaml(GOLDEN_AWS)?);
    doc.meta.id = doc_id.to_string();
    doc.meta.title = title.to_string();
    doc.document_revision = rev;
    Ok(doc)
}

fn audit_evt(event_id: &str, doc_id: &str, action: &str, ts: u64) -> AuditEventRecord {
    AuditEventRecord {
        event_id: event_id.to_string(),
        document_id: Some(doc_id.to_string()),
        actor: "web-user".to_string(),
        action: action.to_string(),
        status: "succeeded".to_string(),
        details_redacted: json!({ "doc": doc_id }),
        created_at_epoch_secs: ts,
    }
}

fn run_document_and_history_conformance<R>(repo: &R) -> TestResult
where
    R: DocumentReadPort
        + DocumentWritePort
        + HistoryCursorPort
        + VersionSnapshotPort
        + AuditLogPort
        + ProposalLifecyclePort,
{
    let doc_id = "conf_doc_1";
    let v0_doc = sample_doc(doc_id, 0, "Conformance v0")?;

    // 1. Pre-document draft proposal linked atomically via `commit_atomic`.
    let draft = ProposalRecord {
        run_id: "prop_v6_create".to_string(),
        target_document_id: doc_id.to_string(),
        document_id: None,
        is_pre_document_draft: true,
        kind: "mcp_proposal".to_string(),
        document_revision: 0,
        fingerprint: "fp-init".to_string(),
        engine_version: "mcp/1".to_string(),
        status: "approved".to_string(),
        state_revision: 0,
        artifact: json!({ "op": "create" }),
        created_at_epoch_secs: 1_000,
        expires_at_epoch_secs: Some(5_000),
        updated_at_epoch_secs: None,
    };
    repo.save_proposal(&draft)?;

    // Stale state_revision on proposal MUST reject and roll back document creation.
    let stale_prop_err = repo
        .commit_atomic(
            &v0_doc,
            None,
            Some(&DocumentVersionRecord {
                version_id: Some("ver_0".to_string()),
                parent_version_id: None,
                actor: "web-user".to_string(),
                summary: "create".to_string(),
                created_at_epoch_secs: 1_010,
            }),
            Some(&audit_evt("evt_fail_prop", doc_id, "create", 1_010)),
            Some(RunCasSpec {
                run_id: "prop_v6_create",
                expected_status: "approved",
                expected_state_revision: 99,
                new_status: "committed",
                now_epoch_secs: 1_010,
                terminal_receipt: None,
            }),
        )
        .err()
        .ok_or("expected stale proposal state_revision conflict")?;
    assert_eq!(stale_prop_err.category, PortErrorCategory::Conflict);
    assert!(repo.get_document(doc_id)?.is_none());
    assert!(repo.list_versions(doc_id)?.is_empty());

    // Valid v6 CAS commit creates doc, version v0, cursor, audit, and links proposal with state_revision=1.
    let receipt_create = ProposalTerminalReceipt {
        run_id: "prop_v6_create".to_string(),
        target_document_id: doc_id.to_string(),
        kind: "mcp_proposal".to_string(),
        terminal_status: "committed".to_string(),
        state_revision: 1,
        proposer_actor: "mcp-agent:test".to_string(),
        reviewer_actor: Some("web-user".to_string()),
        executor_actor: Some("web-user".to_string()),
        summary_redacted: "created doc".to_string(),
        result_metadata_json: json!({ "rev": 0 }),
        created_at_epoch_secs: 1_000,
        decided_at_epoch_secs: 1_010,
        retain_until_epoch_secs: 1_010 + 7 * 86_400,
    };
    let s0 = repo.commit_atomic(
        &v0_doc,
        None,
        Some(&DocumentVersionRecord {
            version_id: Some("ver_0".to_string()),
            parent_version_id: None,
            actor: "web-user".to_string(),
            summary: "create".to_string(),
            created_at_epoch_secs: 1_010,
        }),
        Some(&audit_evt("evt_create", doc_id, "create", 1_010)),
        Some(RunCasSpec {
            run_id: "prop_v6_create",
            expected_status: "approved",
            expected_state_revision: 0,
            new_status: "committed",
            now_epoch_secs: 1_010,
            terminal_receipt: Some(&receipt_create),
        }),
    )?;
    assert_eq!(s0.document_revision, 0);
    let linked = repo
        .get_proposal("prop_v6_create")?
        .ok_or("missing linked proposal")?;
    assert_eq!(linked.document_id.as_deref(), Some(doc_id));
    assert!(!linked.is_pre_document_draft);
    assert_eq!(linked.status, "committed");
    assert_eq!(linked.state_revision, 1);

    // 2. Second version v1 + stale expected_rev CAS rejection.
    let v1_doc = sample_doc(doc_id, 1, "Conformance v1")?;
    let s1 = repo.commit_atomic(
        &v1_doc,
        Some(0),
        Some(&DocumentVersionRecord {
            version_id: Some("ver_1".to_string()),
            parent_version_id: Some("ver_0".to_string()),
            actor: "web-user".to_string(),
            summary: "update".to_string(),
            created_at_epoch_secs: 1_020,
        }),
        Some(&audit_evt("evt_upd_1", doc_id, "update", 1_020)),
        None,
    )?;
    assert_eq!(s1.document_revision, 1);

    let stale_doc = sample_doc(doc_id, 1, "Stale overwrite")?;
    let stale_rev_err = repo
        .commit_atomic(&stale_doc, Some(0), None, None, None)
        .err()
        .ok_or("expected stale document revision conflict")?;
    assert_eq!(stale_rev_err.category, PortErrorCategory::Conflict);

    // 3. `apply_history_cursor_transition_atomic`: Undo & CAS rejection & Redo.
    let undo_doc = sample_doc(doc_id, 2, "Conformance v0")?;
    let undo_cursor = DocumentHistoryCursor {
        document_id: doc_id.to_string(),
        current_version_id: Some("ver_0".to_string()),
        redo_stack: vec!["ver_1".to_string()],
    };
    let stale_undo_err = repo
        .apply_history_cursor_transition_atomic(
            &undo_doc,
            0,
            &undo_cursor,
            &audit_evt("evt_undo_fail", doc_id, "undo_document", 1_030),
            1_030,
        )
        .err()
        .ok_or("expected stale CAS rejection on history cursor transition")?;
    assert_eq!(stale_undo_err.category, PortErrorCategory::Conflict);
    let cursor_unchanged = repo
        .get_history_cursor(doc_id)?
        .ok_or("missing cursor before undo")?;
    assert_eq!(
        cursor_unchanged.current_version_id.as_deref(),
        Some("ver_1")
    );
    assert!(cursor_unchanged.redo_stack.is_empty());

    let s2 = repo.apply_history_cursor_transition_atomic(
        &undo_doc,
        1,
        &undo_cursor,
        &audit_evt("evt_undo_ok", doc_id, "undo_document", 1_031),
        1_031,
    )?;
    assert_eq!(s2.document_revision, 2);
    let after_undo = repo
        .get_history_cursor(doc_id)?
        .ok_or("missing cursor after undo")?;
    assert_eq!(after_undo.current_version_id.as_deref(), Some("ver_0"));
    assert_eq!(after_undo.redo_stack, vec!["ver_1".to_string()]);

    let redo_doc = sample_doc(doc_id, 3, "Conformance v1")?;
    let redo_cursor = DocumentHistoryCursor {
        document_id: doc_id.to_string(),
        current_version_id: Some("ver_1".to_string()),
        redo_stack: Vec::new(),
    };
    let s3 = repo.apply_history_cursor_transition_atomic(
        &redo_doc,
        2,
        &redo_cursor,
        &audit_evt("evt_redo_ok", doc_id, "redo_document", 1_032),
        1_032,
    )?;
    assert_eq!(s3.document_revision, 3);

    // 4. `delete_document_with_receipt_atomic` persists terminal receipt across ON DELETE CASCADE.
    let del_prop = ProposalRecord {
        run_id: "prop_v6_delete".to_string(),
        target_document_id: doc_id.to_string(),
        document_id: Some(doc_id.to_string()),
        is_pre_document_draft: false,
        kind: "mcp_delete_request".to_string(),
        document_revision: 3,
        fingerprint: s3.topology_fingerprint.clone(),
        engine_version: "mcp/1".to_string(),
        status: "approved".to_string(),
        state_revision: 0,
        artifact: json!({ "delete": doc_id }),
        created_at_epoch_secs: 1_040,
        expires_at_epoch_secs: Some(5_000),
        updated_at_epoch_secs: None,
    };
    repo.save_proposal(&del_prop)?;
    let del_receipt = ProposalTerminalReceipt {
        run_id: "prop_v6_delete".to_string(),
        target_document_id: doc_id.to_string(),
        kind: "mcp_delete_request".to_string(),
        terminal_status: "committed".to_string(),
        state_revision: 1,
        proposer_actor: "mcp-agent:test".to_string(),
        reviewer_actor: Some("web-user".to_string()),
        executor_actor: Some("web-user".to_string()),
        summary_redacted: "deleted doc".to_string(),
        result_metadata_json: json!({ "deleted_rev": 3 }),
        created_at_epoch_secs: 1_040,
        decided_at_epoch_secs: 1_050,
        retain_until_epoch_secs: 1_050 + 7 * 86_400,
    };

    // Stale expected_revision fails without deleting doc or writing receipt.
    let stale_del = repo
        .delete_document_with_receipt_atomic(
            2,
            doc_id,
            &audit_evt("evt_del_fail", doc_id, "delete_document", 1_050),
            Some(RunCasSpec {
                run_id: "prop_v6_delete",
                expected_status: "approved",
                expected_state_revision: 0,
                new_status: "committed",
                now_epoch_secs: 1_050,
                terminal_receipt: None,
            }),
            &del_receipt,
        )
        .err()
        .ok_or("expected stale revision conflict on delete")?;
    assert_eq!(stale_del.category, PortErrorCategory::Conflict);
    assert!(repo.get_document(doc_id)?.is_some());
    assert!(repo.get_terminal_receipt("prop_v6_delete")?.is_none());

    // Valid delete removes doc, versions, cursor, and linked proposals, YET preserves receipt + audit!
    repo.delete_document_with_receipt_atomic(
        3,
        doc_id,
        &audit_evt("evt_del_ok", doc_id, "delete_document", 1_051),
        Some(RunCasSpec {
            run_id: "prop_v6_delete",
            expected_status: "approved",
            expected_state_revision: 0,
            new_status: "committed",
            now_epoch_secs: 1_051,
            terminal_receipt: None,
        }),
        &del_receipt,
    )?;
    assert!(repo.get_document(doc_id)?.is_none());
    assert!(repo.list_versions(doc_id)?.is_empty());
    assert!(repo.get_history_cursor(doc_id)?.is_none());
    assert!(repo.get_proposal("prop_v6_delete")?.is_none());
    assert!(repo.get_proposal("prop_v6_create")?.is_none());
    let persisted_receipt = repo
        .get_terminal_receipt("prop_v6_delete")?
        .ok_or("terminal receipt must survive ON DELETE CASCADE")?;
    assert_eq!(persisted_receipt.terminal_status, "committed");
    assert_eq!(persisted_receipt.target_document_id, doc_id);
    assert!(repo
        .list_events(Some(doc_id), 20)?
        .iter()
        .any(|e| e.event_id == "evt_del_ok"));

    Ok(())
}

fn run_runtime_proposals_conformance<R>(repo: &R) -> TestResult
where
    R: DocumentReadPort
        + DocumentWritePort
        + RuntimeRunStore
        + ProposalLifecyclePort
        + ProposalQueryPort,
{
    let doc = sample_doc("conf_runs_doc", 0, "Runs Conformance")?;
    repo.commit_atomic(&doc, None, None, None, None)?;

    for (idx, status) in ["pending_approval", "pending_approval", "pending_approval"]
        .iter()
        .enumerate()
    {
        let prop = ProposalRecord {
            run_id: format!("run_conf_{idx}"),
            target_document_id: doc.meta.id.clone(),
            document_id: Some(doc.meta.id.clone()),
            is_pre_document_draft: false,
            kind: "mcp_proposal".to_string(),
            document_revision: 0,
            fingerprint: "fp-run".to_string(),
            engine_version: "mcp/1".to_string(),
            status: (*status).to_string(),
            state_revision: 0,
            artifact: json!({ "idx": idx }),
            created_at_epoch_secs: 2_000 + idx as u64,
            expires_at_epoch_secs: Some(3_000 + idx as u64),
            updated_at_epoch_secs: None,
        };
        repo.save_proposal(&prop)?;
    }

    // Duplicate save_proposal MUST conflict.
    let dup = repo
        .save_proposal(&ProposalRecord {
            run_id: "run_conf_0".to_string(),
            target_document_id: doc.meta.id.clone(),
            document_id: Some(doc.meta.id.clone()),
            is_pre_document_draft: false,
            kind: "mcp_proposal".to_string(),
            document_revision: 0,
            fingerprint: "fp-run".to_string(),
            engine_version: "mcp/1".to_string(),
            status: "pending_approval".to_string(),
            state_revision: 0,
            artifact: json!({}),
            created_at_epoch_secs: 2_000,
            expires_at_epoch_secs: Some(3_000),
            updated_at_epoch_secs: None,
        })
        .err()
        .ok_or("expected duplicate proposal conflict")?;
    assert_eq!(dup.category, PortErrorCategory::Conflict);

    // CAS transition + stale revision rejection.
    let receipt = ProposalTerminalReceipt {
        run_id: "run_conf_2".to_string(),
        target_document_id: doc.meta.id.clone(),
        kind: "mcp_proposal".to_string(),
        terminal_status: "rejected".to_string(),
        state_revision: 1,
        proposer_actor: "mcp-agent:test".to_string(),
        reviewer_actor: Some("web-user".to_string()),
        executor_actor: None,
        summary_redacted: "rejected".to_string(),
        result_metadata_json: json!({}),
        created_at_epoch_secs: 2_002,
        decided_at_epoch_secs: 2_100,
        retain_until_epoch_secs: 2_100 + 7 * 86_400,
    };
    let updated = repo.transition_run_cas(RunStateCasUpdate {
        run_id: "run_conf_2",
        expected_status: "pending_approval",
        expected_state_revision: 0,
        new_status: "rejected",
        updated_artifact: None,
        now_epoch_secs: 2_100,
        audit_event: Some(&audit_evt("evt_run_rej", &doc.meta.id, "reject", 2_100)),
        terminal_receipt: Some(&receipt),
    })?;
    assert_eq!(updated.state_revision, 1);
    assert_eq!(updated.status, "rejected");

    let stale_cas = repo
        .transition_run_cas(RunStateCasUpdate {
            run_id: "run_conf_2",
            expected_status: "pending_approval",
            expected_state_revision: 0,
            new_status: "approved",
            updated_artifact: None,
            now_epoch_secs: 2_101,
            audit_event: None,
            terminal_receipt: None,
        })
        .err()
        .ok_or("expected stale run CAS conflict")?;
    assert_eq!(stale_cas.category, PortErrorCategory::Conflict);

    // Paged query & sync summaries.
    let (p1, cur1) = repo.query_proposals_paged(&ProposalQueryFilter {
        document_id: Some(doc.meta.id.clone()),
        kinds: Some(vec!["mcp_proposal".to_string()]),
        statuses: None,
        include_terminal: true,
        include_receipts: true,
        cursor: None,
        limit: 2,
    })?;
    assert_eq!(p1.len(), 2);
    assert!(cur1.is_some());
    let (p2, cur2) = repo.query_proposals_paged(&ProposalQueryFilter {
        document_id: Some(doc.meta.id.clone()),
        kinds: Some(vec!["mcp_proposal".to_string()]),
        statuses: None,
        include_terminal: true,
        include_receipts: true,
        cursor: cur1,
        limit: 2,
    })?;
    assert_eq!(p2.len(), 1);
    assert!(cur2.is_none());

    let (sync_page, _) = repo.list_proposal_sync_summaries_paged(&["mcp_proposal"], None, 10)?;
    assert_eq!(sync_page.len(), 3);

    // Retention purge deletes expired runs & old terminal runs while keeping durable receipt.
    let purged = repo.purge_expired_with_retention(3_500, 100)?;
    assert_eq!(purged, 3);
    assert!(repo.get_proposal("run_conf_0")?.is_none());
    assert!(repo.get_terminal_receipt("run_conf_2")?.is_some());
    Ok(())
}

fn run_iac_atomic_conformance<S>(store: &S, root: &std::path::Path) -> TestResult
where
    S: WorkspaceIacReader + WorkspaceIacWriter,
{
    store.write_iac_files_atomic(&[
        ("main.tf".to_string(), "initial = 1\n".to_string()),
        ("vars.tfvars".to_string(), "env = \"dev\"\n".to_string()),
    ])?;

    // Error on second file (invalid extension / path traversal / size limit) MUST roll back batch.
    let bad_ext = store
        .write_iac_files_atomic(&[
            ("main.tf".to_string(), "mutated = 2\n".to_string()),
            ("outputs.tf".to_string(), "output \"x\" {}\n".to_string()),
            ("bad.exe".to_string(), "nope".to_string()),
        ])
        .err()
        .ok_or("expected extension failure")?;
    assert_eq!(bad_ext.category, PortErrorCategory::InvalidInput);
    assert_eq!(
        store.read_bounded_iac_file("main.tf", MAX_IAC_FILE_BYTES)?,
        "initial = 1\n"
    );
    assert!(!root.join("outputs.tf").exists());

    let bad_size = store
        .write_iac_files_atomic(&[
            ("main.tf".to_string(), "mutated = 3\n".to_string()),
            ("big.tf".to_string(), "x".repeat(MAX_IAC_FILE_BYTES + 1)),
        ])
        .err()
        .ok_or("expected size failure")?;
    assert_eq!(bad_size.category, PortErrorCategory::SizeLimit);
    assert_eq!(
        store.read_bounded_iac_file("main.tf", MAX_IAC_FILE_BYTES)?,
        "initial = 1\n"
    );

    // Valid multi-file batch promotes all files cleanly with zero leftover .p2a-tmp / .p2a-bak files.
    store.write_iac_files_atomic(&[
        ("main.tf".to_string(), "final = 4\n".to_string()),
        (
            "sub/outputs.tf".to_string(),
            "output \"y\" { value = 1 }\n".to_string(),
        ),
    ])?;
    assert_eq!(
        store.read_bounded_iac_file("main.tf", MAX_IAC_FILE_BYTES)?,
        "final = 4\n"
    );
    assert_eq!(
        store.read_bounded_iac_file("sub/outputs.tf", MAX_IAC_FILE_BYTES)?,
        "output \"y\" { value = 1 }\n"
    );
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let s = name.to_string_lossy();
        assert!(!s.contains(".p2a-tmp") && !s.contains(".p2a-bak"));
    }
    Ok(())
}

#[test]
fn sqlite_in_memory_and_file_satisfy_full_port_conformance() -> TestResult {
    let mem_repo = SqliteRepository::open_in_memory()?;
    run_document_and_history_conformance(&mem_repo)?;
    run_runtime_proposals_conformance(&mem_repo)?;

    let dir = temp_dir("sqlite_file");
    let db_path = dir.join("conformance.sqlite");
    let file_repo = SqliteRepository::open(&db_path)?;
    run_document_and_history_conformance(&file_repo)?;
    run_runtime_proposals_conformance(&file_repo)?;
    drop(file_repo);
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn workspace_project_store_satisfies_iac_atomic_conformance() -> TestResult {
    let dir = temp_dir("iac_atomic");
    let store = WorkspaceProjectStore::new(&dir)?;
    run_iac_atomic_conformance(&store, &dir)?;
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

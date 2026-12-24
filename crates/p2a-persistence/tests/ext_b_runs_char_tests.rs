//! Characterization tests for `p2a_persistence::sqlite::runs` (`EXT-B` split invariant).

use std::path::PathBuf;

use p2a_persistence::{SqliteRepository, CURRENT_DB_MIGRATION_VERSION};
use p2a_ports::{
    AuditEventRecord, AuditLogPort, PortErrorCategory, ProposalLifecyclePort, ProposalQueryFilter,
    ProposalQueryPort, ProposalRecord, ProposalTerminalReceipt, RunStateCasUpdate,
    RuntimeRunRecord, RuntimeRunStore,
};
use p2a_schema::parse_yaml;
use serde_json::json;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!(
        "p2a_ext_b_runs_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn runs_save_get_list_sync_summaries_and_expiry_purge_characterization() {
    let dir = temp_dir("basic");
    let db_path = dir.join("runs_char.sqlite");
    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        repo.migration_version().ok(),
        Some(CURRENT_DB_MIGRATION_VERSION)
    );

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc_id = doc.meta.id.clone();
    assert!(repo.save_document(None, &doc, 1_000).is_ok());

    // Save two runs with the same created_at to verify deterministic ORDER BY created_at DESC, run_id ASC
    let r_b = RuntimeRunRecord {
        run_id: "run_b".to_string(),
        document_id: doc_id.clone(),
        kind: "waf_review".to_string(),
        document_revision: 0,
        fingerprint: "fp-1".to_string(),
        engine_version: "waf/1".to_string(),
        status: "completed".to_string(),
        artifact: json!({ "api_key": "sk-proj-1234567890abcdef1234567890" }),
        created_at_epoch_secs: 2_000,
        expires_at_epoch_secs: Some(2_500),
    };
    let r_a = RuntimeRunRecord {
        run_id: "run_a".to_string(),
        document_id: doc_id.clone(),
        kind: "waf_review".to_string(),
        document_revision: 0,
        fingerprint: "fp-1".to_string(),
        engine_version: "waf/1".to_string(),
        status: "completed".to_string(),
        artifact: json!({ "score": 95 }),
        created_at_epoch_secs: 2_000,
        expires_at_epoch_secs: None,
    };
    let r_prop = RuntimeRunRecord {
        run_id: "run_prop_committed".to_string(),
        document_id: doc_id.clone(),
        kind: "mcp_proposal".to_string(),
        document_revision: 0,
        fingerprint: "fp-1".to_string(),
        engine_version: "mcp/1".to_string(),
        status: "committed".to_string(),
        artifact: json!({ "ok": true }),
        created_at_epoch_secs: 2_100,
        expires_at_epoch_secs: Some(2_500),
    };

    assert!(repo.save_run(&r_b).is_ok());
    assert!(repo.save_run(&r_a).is_ok());
    assert!(repo.save_run(&r_prop).is_ok());

    let fetched = repo
        .get_run("run_b")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fetched.artifact["api_key"], "[REDACTED]");
    assert!(repo.get_run("missing_run").ok().flatten().is_none());

    let listed = repo
        .list_runs(&doc_id, Some("waf_review"), 10)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let listed_ids: Vec<&str> = listed.iter().map(|r| r.run_id.as_str()).collect();
    assert_eq!(listed_ids, vec!["run_a", "run_b"]);

    let summaries = repo
        .list_run_sync_summaries("waf_review", 10)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].run_id, "run_a");

    // purge_expired_runs removes expired waf_review ('run_b'), preserves committed mcp_proposal ('run_prop_committed')
    let purged = repo
        .purge_expired_runs(2_500)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(purged, 1);
    assert!(repo.get_run("run_b").ok().flatten().is_none());
    assert!(repo.get_run("run_prop_committed").ok().flatten().is_some());

    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn proposals_cas_redaction_paging_and_terminal_receipts_characterization() {
    let dir = temp_dir("cas");
    let db_path = dir.join("proposals_char.sqlite");
    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc_id = doc.meta.id.clone();
    assert!(repo.save_document(None, &doc, 1_000).is_ok());

    // 1. Pre-document draft proposal (document_id = None)
    let draft = ProposalRecord {
        run_id: "prop_draft_1".to_string(),
        target_document_id: "draft_target".to_string(),
        document_id: None,
        is_pre_document_draft: true,
        kind: "long_spec_preview".to_string(),
        document_revision: 0,
        fingerprint: "fp-draft".to_string(),
        engine_version: "ls/1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: json!({ "token": "AKIAIOSFODNN7EXAMPLE" }),
        created_at_epoch_secs: 3_000,
        expires_at_epoch_secs: Some(3_900),
        updated_at_epoch_secs: None,
    };
    assert!(repo.save_proposal(&draft).is_ok());
    let fetched_draft = repo
        .get_proposal("prop_draft_1")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert!(fetched_draft.is_pre_document_draft);
    assert_eq!(fetched_draft.document_id, None);
    assert_eq!(fetched_draft.artifact["token"], "[REDACTED]");

    // 2. Linked proposal -> CAS conflict checks + valid transition with audit & receipt
    let linked = ProposalRecord {
        run_id: "prop_linked_2".to_string(),
        target_document_id: doc_id.clone(),
        document_id: Some(doc_id.clone()),
        is_pre_document_draft: false,
        kind: "mcp_proposal".to_string(),
        document_revision: 0,
        fingerprint: "fp-linked".to_string(),
        engine_version: "mcp/1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: json!({ "step": 1 }),
        created_at_epoch_secs: 3_100,
        expires_at_epoch_secs: Some(4_000),
        updated_at_epoch_secs: None,
    };
    assert!(repo.save_proposal(&linked).is_ok());

    // Missing run_id -> NotFound
    let missing_err = repo
        .transition_run_cas(RunStateCasUpdate {
            run_id: "prop_missing",
            expected_status: "pending_approval",
            expected_state_revision: 0,
            new_status: "committed",
            updated_artifact: None,
            now_epoch_secs: 3_200,
            audit_event: None,
            terminal_receipt: None,
        })
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(missing_err.category, PortErrorCategory::NotFound);

    // Wrong state_revision -> Conflict
    let stale_err = repo
        .transition_run_cas(RunStateCasUpdate {
            run_id: "prop_linked_2",
            expected_status: "pending_approval",
            expected_state_revision: 99,
            new_status: "committed",
            updated_artifact: None,
            now_epoch_secs: 3_200,
            audit_event: None,
            terminal_receipt: None,
        })
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale_err.category, PortErrorCategory::Conflict);

    let audit = AuditEventRecord {
        event_id: "evt_cas_1".to_string(),
        document_id: Some(doc_id.clone()),
        actor: "human:reviewer".to_string(),
        action: "commit_proposal".to_string(),
        status: "committed".to_string(),
        details_redacted: json!({ "run_id": "prop_linked_2" }),
        created_at_epoch_secs: 3_200,
    };
    let receipt = ProposalTerminalReceipt {
        run_id: "prop_linked_2".to_string(),
        target_document_id: doc_id.clone(),
        kind: "mcp_proposal".to_string(),
        terminal_status: "committed".to_string(),
        state_revision: 1,
        proposer_actor: "mcp-agent:test".to_string(),
        reviewer_actor: Some("human:reviewer".to_string()),
        executor_actor: Some("human:reviewer".to_string()),
        summary_redacted: "committed with AKIAIOSFODNN7EXAMPLE".to_string(),
        result_metadata_json: json!({ "password": "secret-password-value" }),
        created_at_epoch_secs: 3_100,
        decided_at_epoch_secs: 3_200,
        retain_until_epoch_secs: 3_200 + 7 * 86_400,
    };
    let new_art = json!({ "step": 2 });
    let updated = repo
        .transition_run_cas(RunStateCasUpdate {
            run_id: "prop_linked_2",
            expected_status: "pending_approval",
            expected_state_revision: 0,
            new_status: "committed",
            updated_artifact: Some(&new_art),
            now_epoch_secs: 3_200,
            audit_event: Some(&audit),
            terminal_receipt: Some(&receipt),
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(updated.status, "committed");
    assert_eq!(updated.state_revision, 1);
    assert_eq!(updated.updated_at_epoch_secs, Some(3_200));
    assert_eq!(updated.artifact, json!({ "step": 2 }));

    let stored_receipt = repo
        .get_terminal_receipt("prop_linked_2")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert!(!stored_receipt
        .summary_redacted
        .contains("AKIAIOSFODNN7EXAMPLE"));
    assert_eq!(
        stored_receipt.result_metadata_json["password"],
        "[REDACTED]"
    );
    assert_eq!(stored_receipt.retain_until_epoch_secs, 3_200 + 7 * 86_400);

    let events = repo
        .list_events(Some(&doc_id), 10)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(events.iter().any(|e| e.event_id == "evt_cas_1"));

    // Paging + sync summaries
    let (page1, cursor1) = repo
        .query_proposals_paged(&ProposalQueryFilter {
            document_id: None,
            kinds: None,
            statuses: None,
            include_terminal: true,
            include_receipts: true,
            cursor: None,
            limit: 1,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(page1.len(), 1);
    assert_eq!(page1[0].run_id, "prop_linked_2");
    assert!(cursor1.is_some());

    let (page2, cursor2) = repo
        .query_proposals_paged(&ProposalQueryFilter {
            document_id: None,
            kinds: None,
            statuses: None,
            include_terminal: true,
            include_receipts: true,
            cursor: cursor1,
            limit: 1,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(page2.len(), 1);
    assert_eq!(page2[0].run_id, "prop_draft_1");
    assert!(cursor2.is_none());

    let (sync_items, sync_cur) = repo
        .list_proposal_sync_summaries_paged(&["mcp_proposal", "long_spec_preview"], None, 10)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(sync_items.len(), 2);
    assert!(sync_cur.is_none());

    // purge_expired_with_retention(4000, 100) => cutoff=3900:
    // removes expired pending draft ('prop_draft_1', expires_at=3900<=4000) AND old committed run
    // ('prop_linked_2', updated_at=3200<=3900) while keeping terminal receipt until 3200 + 7d.
    let purged = repo
        .purge_expired_with_retention(4_000, 100)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(purged, 2);
    assert!(repo.get_proposal("prop_draft_1").ok().flatten().is_none());
    assert!(repo.get_proposal("prop_linked_2").ok().flatten().is_none());
    assert!(repo
        .get_terminal_receipt("prop_linked_2")
        .ok()
        .flatten()
        .is_some());

    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receipt_retention_stored_verbatim_and_cleanup_filters_are_parameterized() {
    let dir = temp_dir("policy_lift");
    let db_path = dir.join("policy_lift.sqlite");
    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let proposal_repo = repo.proposals();

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc_id = doc.meta.id.clone();
    assert!(repo.save_document(None, &doc, 1_000).is_ok());

    // 1. Custom short retain_until_epoch_secs MUST NOT be overridden to decided_at + 7d.
    let prop = ProposalRecord {
        run_id: "prop_short_retain".to_string(),
        target_document_id: doc_id.clone(),
        document_id: Some(doc_id.clone()),
        is_pre_document_draft: false,
        kind: "custom_proposal".to_string(),
        document_revision: 0,
        fingerprint: "fp-short".to_string(),
        engine_version: "1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: json!({ "step": 1 }),
        created_at_epoch_secs: 1_000,
        expires_at_epoch_secs: Some(1_500),
        updated_at_epoch_secs: None,
    };
    assert!(proposal_repo.save_proposal(&prop).is_ok());

    let receipt = ProposalTerminalReceipt {
        run_id: "prop_short_retain".to_string(),
        target_document_id: doc_id.clone(),
        kind: "custom_proposal".to_string(),
        terminal_status: "committed".to_string(),
        state_revision: 1,
        proposer_actor: "mcp-agent:test".to_string(),
        reviewer_actor: Some("cli-user".to_string()),
        executor_actor: Some("cli-user".to_string()),
        summary_redacted: "short retain".to_string(),
        result_metadata_json: json!({}),
        created_at_epoch_secs: 1_000,
        decided_at_epoch_secs: 1_100,
        retain_until_epoch_secs: 1_250,
    };
    assert!(proposal_repo
        .transition_run_cas(RunStateCasUpdate {
            run_id: "prop_short_retain",
            expected_status: "pending_approval",
            expected_state_revision: 0,
            new_status: "committed",
            updated_artifact: None,
            now_epoch_secs: 1_100,
            audit_event: None,
            terminal_receipt: Some(&receipt),
        })
        .is_ok());

    let stored = proposal_repo
        .get_terminal_receipt("prop_short_retain")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stored.retain_until_epoch_secs, 1_250);

    // 2. Caller-supplied protected kind preserves committed custom_proposal on filtered purge.
    let custom_run = RuntimeRunRecord {
        run_id: "run_custom_committed".to_string(),
        document_id: doc_id.clone(),
        kind: "custom_proposal".to_string(),
        document_revision: 0,
        fingerprint: "fp-1".to_string(),
        engine_version: "1".to_string(),
        status: "custom_done".to_string(),
        artifact: json!({}),
        created_at_epoch_secs: 1_000,
        expires_at_epoch_secs: Some(1_200),
    };
    let disposable_run = RuntimeRunRecord {
        run_id: "run_disposable".to_string(),
        document_id: doc_id,
        kind: "waf_review".to_string(),
        document_revision: 0,
        fingerprint: "fp-1".to_string(),
        engine_version: "1".to_string(),
        status: "completed".to_string(),
        artifact: json!({}),
        created_at_epoch_secs: 1_000,
        expires_at_epoch_secs: Some(1_200),
    };
    assert!(proposal_repo.save_run(&custom_run).is_ok());
    assert!(proposal_repo.save_run(&disposable_run).is_ok());

    let purged_runs = proposal_repo
        .purge_expired_runs_filtered(
            1_200,
            &["custom_proposal".to_string()],
            &["pending_approval".to_string()],
        )
        .ok()
        .unwrap_or(0);
    assert_eq!(purged_runs, 1);
    assert!(proposal_repo
        .get_run("run_disposable")
        .ok()
        .flatten()
        .is_none());
    assert!(proposal_repo
        .get_run("run_custom_committed")
        .ok()
        .flatten()
        .is_some());

    // 3. Parameterized terminal status + receipt expiry at exact 1_250 deletes both.
    let purged_ret = proposal_repo
        .purge_expired_with_retention_filtered(
            1_250,
            50,
            &["pending_approval".to_string()],
            &["committed".to_string(), "custom_done".to_string()],
        )
        .ok()
        .unwrap_or(0);
    assert_eq!(purged_ret, 3);
    assert!(proposal_repo
        .get_terminal_receipt("prop_short_retain")
        .ok()
        .flatten()
        .is_none());

    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
}

//! Integration tests for MCP Approval Inbox, Visual Preview, No-Self-Approval,
//! and Cross-Process SQLite WAL SSE Sync (`WLP-3`).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_application::MCP_PROPOSAL_RUN_KIND;
use p2a_infrastructure::AppContainer;
use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken, RuntimeRunRecord};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use prompt2aws_server::workbench::wal_watcher::{poll_wal_once, WalWatcherState};
use prompt2aws_server::{build_router, generate_session_token, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

fn setup_server(tag: &str) -> (axum::Router, Arc<ServerState>, String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("p2a_wlp3_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = generate_session_token()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let state = ServerState::new(container.services(), token.clone(), None);
    (build_router(Arc::clone(&state)), state, token, dir)
}

async fn read_json(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    serde_json::from_slice(&bytes).ok().unwrap_or(Value::Null)
}

async fn create_sample_doc(
    app: &axum::Router,
    token: &str,
    doc_id: &str,
    title: &str,
) -> ArchitectureDocument {
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", token)
                .body(Body::from(
                    json!({
                        "sample_id": "ha_three_tier",
                        "document_id": doc_id,
                        "title": title
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_json(resp).await;
    serde_json::from_value(body["document"].clone())
        .ok()
        .unwrap_or_else(|| unreachable!())
}

#[tokio::test]
async fn mcp_inbox_preview_two_step_approve_reject_and_expired_flow() {
    let (app, state, token, dir) = setup_server("inbox");
    let doc = create_sample_doc(&app, &token, "mcp_inbox_doc", "MCP Inbox Base").await;
    let fp = fingerprint_topology(&doc).ok().unwrap_or_default();
    let now = now_secs();

    let mut proposed_doc = doc.clone();
    proposed_doc.meta.title = "MCP Inbox Updated".to_string();

    let mut valid_binding = ApprovalToken {
        token_id: "tok_inbox_1".to_string(),
        proposal_id: "mcp_p_valid".to_string(),
        action: "commit_ai_proposal".to_string(),
        actor: ApprovalActor::McpAgent {
            client: "claude-desktop".to_string(),
        },
        document_id: doc.meta.id.clone(),
        expected_revision: doc.document_revision,
        topology_fingerprint: fp.clone(),
        expires_at_epoch_secs: now + 900,
        nonce: "nonce_inbox_1".to_string(),
        signature: None,
    };
    assert!(state
        .services
        .approval_verifier
        .sign_token(&mut valid_binding)
        .is_ok());

    // 1. Save pending proposal (with binding), rejectable proposal, expired proposal, and no-binding proposal.
    assert!(state
        .services
        .runtime_runs
        .save_run(&RuntimeRunRecord {
            run_id: "mcp_p_valid".to_string(),
            document_id: doc.meta.id.clone(),
            kind: MCP_PROPOSAL_RUN_KIND.to_string(),
            document_revision: doc.document_revision,
            fingerprint: fp.clone(),
            engine_version: "prompt2aws-mcp/test".to_string(),
            status: "pending_approval".to_string(),
            artifact: json!({
                "proposed_doc": proposed_doc,
                "approval_binding": valid_binding,
                "diff": { "patch_summary": "Rename to Updated", "affected_elements": 1 }
            }),
            created_at_epoch_secs: now,
            expires_at_epoch_secs: Some(now + 900),
        })
        .is_ok());

    assert!(state
        .services
        .runtime_runs
        .save_run(&RuntimeRunRecord {
            run_id: "mcp_p_reject".to_string(),
            document_id: doc.meta.id.clone(),
            kind: MCP_PROPOSAL_RUN_KIND.to_string(),
            document_revision: doc.document_revision,
            fingerprint: fp.clone(),
            engine_version: "prompt2aws-mcp/test".to_string(),
            status: "pending_approval".to_string(),
            artifact: json!({
                "proposed_doc": proposed_doc,
                "diff": { "patch_summary": "Reject me" }
            }),
            created_at_epoch_secs: now - 10,
            expires_at_epoch_secs: Some(now + 900),
        })
        .is_ok());

    assert!(state
        .services
        .runtime_runs
        .save_run(&RuntimeRunRecord {
            run_id: "mcp_p_expired".to_string(),
            document_id: doc.meta.id.clone(),
            kind: MCP_PROPOSAL_RUN_KIND.to_string(),
            document_revision: doc.document_revision,
            fingerprint: fp.clone(),
            engine_version: "prompt2aws-mcp/test".to_string(),
            status: "pending_approval".to_string(),
            artifact: json!({
                "proposed_doc": proposed_doc,
                "diff": { "patch_summary": "Expired proposal" }
            }),
            created_at_epoch_secs: now - 1000,
            expires_at_epoch_secs: Some(now - 5),
        })
        .is_ok());

    // 2. GET /mcp-proposals returns schema_version=1, inbox items including expired labeled "expired".
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/documents/mcp_inbox_doc/mcp-proposals")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_json = read_json(list_resp).await;
    assert_eq!(list_json["api_version"], "v1");
    assert_eq!(list_json["schema_version"], 1);
    let proposals = list_json["proposals"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(proposals.len(), 3);
    let valid_item = proposals
        .iter()
        .find(|p| p["proposal_id"] == "mcp_p_valid")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(valid_item["schema_version"], 1);
    assert_eq!(valid_item["status"], "pending_approval");
    assert_eq!(valid_item["actor"], "mcp-agent:claude-desktop");
    let expired_item = proposals
        .iter()
        .find(|p| p["proposal_id"] == "mcp_p_expired")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(expired_item["status"], "expired");

    // 3. GET /mcp-proposals/{pid}/preview returns proposed_document + page_layouts + validation + diff.
    let preview_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/documents/mcp_inbox_doc/mcp-proposals/mcp_p_valid/preview")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(preview_resp.status(), StatusCode::OK);
    let preview_json = read_json(preview_resp).await;
    assert_eq!(preview_json["api_version"], "v1");
    assert_eq!(preview_json["schema_version"], 1);
    assert_eq!(
        preview_json["proposed_document"]["meta"]["title"],
        "MCP Inbox Updated"
    );
    assert!(!preview_json["page_layouts"]
        .as_array()
        .unwrap_or(&vec![])
        .is_empty());
    assert!(preview_json["validation"].is_object());
    assert_eq!(preview_json["diff"]["patch_summary"], "Rename to Updated");

    // Preview on expired proposal returns status "expired" so UI can inspect while disabling Approve.
    let exp_preview = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/documents/mcp_inbox_doc/mcp-proposals/mcp_p_expired/preview")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(exp_preview.status(), StatusCode::OK);
    let exp_preview_json = read_json(exp_preview).await;
    assert_eq!(exp_preview_json["status"], "expired");

    // 4. Attempting approve on proposal with NO approval_binding and NO approval_token -> 428 APP_APPROVAL_REQUIRED.
    let no_self_approve = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/mcp_inbox_doc/mcp-proposals/mcp_p_reject/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({ "decision": "approve", "expected_document_revision": doc.document_revision })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(no_self_approve.status(), StatusCode::PRECONDITION_REQUIRED);
    let no_self_json = read_json(no_self_approve).await;
    assert_eq!(no_self_json["code"], "APP_APPROVAL_REQUIRED");

    // 5. Expired proposal cannot be approved -> 410 GONE.
    let exp_decide = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/mcp_inbox_doc/mcp-proposals/mcp_p_expired/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({ "decision": "mark_approved", "expected_document_revision": doc.document_revision })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(exp_decide.status(), StatusCode::GONE);

    // 6. Reject marks rejected.
    let rej_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/mcp_inbox_doc/mcp-proposals/mcp_p_reject/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(json!({ "decision": "reject" }).to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rej_resp.status(), StatusCode::OK);
    let rej_json = read_json(rej_resp).await;
    assert_eq!(rej_json["status"], "rejected");

    // 7. Two-step mark_approved -> approve commits, bumps revision, and records audit event.
    let mark_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/mcp_inbox_doc/mcp-proposals/mcp_p_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "decision": "mark_approved",
                        "expected_document_revision": doc.document_revision
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mark_resp.status(), StatusCode::OK);

    let approve_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/mcp_inbox_doc/mcp-proposals/mcp_p_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "decision": "approve",
                        "expected_document_revision": doc.document_revision
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(approve_resp.status(), StatusCode::OK);
    let approve_json = read_json(approve_resp).await;
    assert_eq!(approve_json["status"], "committed");
    assert_eq!(approve_json["committed"], true);
    assert_eq!(
        approve_json["document"]["document_revision"],
        doc.document_revision + 1
    );

    let audit_events = state
        .services
        .workspace()
        .list_audit_events(Some("mcp_inbox_doc"), 20)
        .ok()
        .unwrap_or_default();
    assert!(audit_events
        .iter()
        .any(|e| e.action == "commit_mcp_proposal" && e.status == "succeeded"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn wal_watcher_captures_baseline_without_false_positives_and_emits_external_changes() {
    let (app, state, token, dir) = setup_server("wal");
    let mut rx = state.events_tx.subscribe();
    let mut doc = create_sample_doc(&app, &token, "wal_doc_1", "WAL Base").await;
    while rx.try_recv().is_ok() {}

    // 1. Initial baseline poll MUST NOT emit any SSE events.
    let mut watcher = WalWatcherState::default();
    let baseline_emitted = poll_wal_once(&state, &mut watcher).await.ok().unwrap_or(99);
    assert_eq!(baseline_emitted, 0);
    assert!(rx.try_recv().is_err(), "baseline poll must not emit events");

    // 2. External document mutation + external mcp_proposal persisted directly to services (bypassing HTTP).
    let now = now_secs();
    doc.document_revision = 1;
    doc.meta.title = "WAL External Edit".to_string();
    let snap = state.services.catalog.snapshot();
    assert!(state
        .services
        .workspace()
        .save_document(
            Some(0),
            &doc,
            &snap,
            &ApprovalActor::CliUser,
            "External CLI edit",
            None,
            state.services.approval_verifier.as_ref(),
            now
        )
        .is_ok());

    let fp = fingerprint_topology(&doc).ok().unwrap_or_default();
    let mut tok = ApprovalToken {
        token_id: "tok_wal_1".to_string(),
        proposal_id: "mcp_wal_1".to_string(),
        action: ApprovalAction::CommitAiProposal.as_str().to_string(),
        actor: ApprovalActor::McpAgent {
            client: "cursor".to_string(),
        },
        document_id: doc.meta.id.clone(),
        expected_revision: 1,
        topology_fingerprint: fp.clone(),
        expires_at_epoch_secs: now + 600,
        nonce: "nonce_wal_1".to_string(),
        signature: None,
    };
    assert!(state
        .services
        .approval_verifier
        .sign_token(&mut tok)
        .is_ok());
    assert!(state
        .services
        .runtime_runs
        .save_run(&RuntimeRunRecord {
            run_id: "mcp_wal_1".to_string(),
            document_id: doc.meta.id.clone(),
            kind: MCP_PROPOSAL_RUN_KIND.to_string(),
            document_revision: 1,
            fingerprint: fp,
            engine_version: "prompt2aws-mcp/test".to_string(),
            status: "pending_approval".to_string(),
            artifact: json!({
                "proposed_doc": doc,
                "approval_binding": tok,
                "diff": { "patch_summary": "WAL test proposal" }
            }),
            created_at_epoch_secs: now,
            expires_at_epoch_secs: Some(now + 600),
        })
        .is_ok());

    let emitted = poll_wal_once(&state, &mut watcher).await.ok().unwrap_or(0);
    assert_eq!(emitted, 2);

    let mut seen_doc = false;
    let mut seen_mcp = false;
    while let Ok(raw) = rx.try_recv() {
        let ev: Value = serde_json::from_str(&raw).ok().unwrap_or(Value::Null);
        assert_eq!(ev["schema_version"], 1);
        match ev["event"].as_str() {
            Some("external_doc_updated") => {
                assert_eq!(ev["data"]["schema_version"], 1);
                assert_eq!(ev["data"]["document_id"], "wal_doc_1");
                assert_eq!(ev["data"]["revision"], 1);
                seen_doc = true;
            }
            Some("mcp_proposals_changed") => {
                assert_eq!(ev["data"]["schema_version"], 1);
                assert_eq!(ev["data"]["document_id"], "wal_doc_1");
                assert_eq!(ev["data"]["pending_count"], 1);
                seen_mcp = true;
            }
            _ => {}
        }
    }
    assert!(seen_doc, "expected external_doc_updated event");
    assert!(seen_mcp, "expected mcp_proposals_changed event");

    // 3. Self-echo suppression: internal HTTP revision recorded -> wal_watcher skips emitting external_doc_updated.
    doc.document_revision = 2;
    assert!(state
        .services
        .workspace()
        .save_document(
            Some(1),
            &doc,
            &snap,
            &ApprovalActor::WebUser,
            "HTTP internal save",
            None,
            state.services.approval_verifier.as_ref(),
            now + 1
        )
        .is_ok());
    state.record_internal_doc_revision("wal_doc_1", 2);
    let self_echo = poll_wal_once(&state, &mut watcher).await.ok().unwrap_or(99);
    assert_eq!(self_echo, 0);
    assert!(
        rx.try_recv().is_err(),
        "internal revision must be suppressed"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

struct FailingDocRepo {
    retryable: bool,
}

impl FailingDocRepo {
    fn simulated_err(&self) -> p2a_ports::PortError {
        p2a_ports::PortError::new(
            p2a_ports::port_error_codes::INTERNAL,
            p2a_ports::PortErrorCategory::Internal,
            "simulated lock busy",
            self.retryable,
        )
    }
}

impl p2a_ports::DocumentRepository for FailingDocRepo {
    fn get_document(
        &self,
        _id: &str,
    ) -> Result<Option<ArchitectureDocument>, p2a_ports::PortError> {
        Err(self.simulated_err())
    }

    fn save_document(
        &self,
        _expected_revision: Option<u64>,
        _doc: &ArchitectureDocument,
        _updated_at_epoch_secs: u64,
    ) -> Result<p2a_ports::DocumentSummary, p2a_ports::PortError> {
        Err(self.simulated_err())
    }

    fn commit_document_change_atomic(
        &self,
        _doc: &ArchitectureDocument,
        _expected_rev: Option<u64>,
        _version_snapshot: Option<&p2a_ports::DocumentVersionRecord>,
        _audit_event: Option<&p2a_ports::AuditEventRecord>,
        _run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<p2a_ports::DocumentSummary, p2a_ports::PortError> {
        Err(self.simulated_err())
    }

    fn list_documents(&self) -> Result<Vec<p2a_ports::DocumentSummary>, p2a_ports::PortError> {
        Err(self.simulated_err())
    }

    fn delete_document(
        &self,
        _expected_revision: u64,
        _id: &str,
    ) -> Result<(), p2a_ports::PortError> {
        Err(self.simulated_err())
    }

    fn commit_document_change_with_cas_v6(
        &self,
        _doc: &ArchitectureDocument,
        _expected_rev: Option<u64>,
        _version_snapshot: Option<&p2a_ports::DocumentVersionRecord>,
        _audit_event: Option<&p2a_ports::AuditEventRecord>,
        _run_cas: Option<p2a_ports::RunCasSpec<'_>>,
    ) -> Result<p2a_ports::DocumentSummary, p2a_ports::PortError> {
        Err(self.simulated_err())
    }

    fn delete_document_with_receipt_atomic(
        &self,
        _expected_revision: u64,
        _id: &str,
        _audit_event: &p2a_ports::AuditEventRecord,
        _run_cas: Option<p2a_ports::RunCasSpec<'_>>,
        _receipt: &p2a_ports::ProposalTerminalReceipt,
    ) -> Result<(), p2a_ports::PortError> {
        Err(self.simulated_err())
    }
}

#[tokio::test]
async fn wal_watcher_coalesces_over_32_events_and_propagates_retryable_backoff_errors() {
    let (app, state, token, dir) = setup_server("wal_overflow");
    let mut rx = state.events_tx.subscribe();
    let template_doc = create_sample_doc(&app, &token, "wal_tpl", "Template").await;
    while rx.try_recv().is_ok() {}

    // 1. Baseline poll with 1 doc -> 0 events.
    let mut watcher = WalWatcherState::default();
    assert_eq!(poll_wal_once(&state, &mut watcher).await.ok(), Some(0));

    // 2. Exactly 32 external doc creations -> emits 32 individual `external_doc_updated` events.
    let now = now_secs();
    let snap = state.services.catalog.snapshot();
    for idx in 1..=32 {
        let mut d = template_doc.clone();
        d.meta.id = format!("wal_batch_32_{idx:02}");
        d.meta.title = format!("Batch {idx}");
        assert!(state
            .services
            .workspace()
            .save_document(
                None,
                &d,
                &snap,
                &ApprovalActor::CliUser,
                "ext 32",
                None,
                state.services.approval_verifier.as_ref(),
                now
            )
            .is_ok());
    }
    assert_eq!(poll_wal_once(&state, &mut watcher).await.ok(), Some(32));
    let mut count_32 = 0;
    while let Ok(raw) = rx.try_recv() {
        let ev: Value = serde_json::from_str(&raw).ok().unwrap_or(Value::Null);
        assert_eq!(ev["event"], "external_doc_updated");
        count_32 += 1;
    }
    assert_eq!(count_32, 32);

    // 3. 33 external doc creations in one tick (> MAX_EVENTS_PER_TICK=32) -> coalesces to 1 `external_workspace_changed`.
    for idx in 1..=33 {
        let mut d = template_doc.clone();
        d.meta.id = format!("wal_batch_33_{idx:02}");
        d.meta.title = format!("Overflow {idx}");
        assert!(state
            .services
            .workspace()
            .save_document(
                None,
                &d,
                &snap,
                &ApprovalActor::CliUser,
                "ext 33",
                None,
                state.services.approval_verifier.as_ref(),
                now + 1
            )
            .is_ok());
    }
    assert_eq!(poll_wal_once(&state, &mut watcher).await.ok(), Some(1));
    let raw = rx.try_recv().ok().unwrap_or_default();
    let overflow_ev: Value = serde_json::from_str(&raw).ok().unwrap_or(Value::Null);
    assert_eq!(overflow_ev["schema_version"], 1);
    assert_eq!(overflow_ev["event"], "external_workspace_changed");
    assert_eq!(overflow_ev["data"]["schema_version"], 1);
    assert_eq!(overflow_ev["data"]["changed_count"], 33);
    assert!(rx.try_recv().is_err());

    // 4. Retryable error propagation (e.g. SQLite LOCK_BUSY) vs non-retryable error for spawn_wal_watcher backoff.
    let base = Arc::clone(&state.services);
    for retryable in [true, false] {
        let failing_docs: Arc<dyn p2a_ports::DocumentRepository> =
            Arc::new(FailingDocRepo { retryable });
        let failing_services = Arc::new(p2a_application::AppServices {
            catalog: Arc::clone(&base.catalog),
            validator: Arc::clone(&base.validator),
            iac: Arc::clone(&base.iac),
            simulation: Arc::clone(&base.simulation),
            governance: base.governance,
            pricing: base.pricing,
            samples: Arc::clone(&base.samples),
            models: Arc::clone(&base.models),
            runtime_runs: Arc::clone(&base.runtime_runs),
            docs: failing_docs,
            versions: Arc::clone(&base.versions),
            audit: Arc::clone(&base.audit),
            chat_history: Arc::clone(&base.chat_history),
            policy: Arc::clone(&base.policy),
            approval_verifier: Arc::clone(&base.approval_verifier),
            cloud_discovery_factory: Arc::clone(&base.cloud_discovery_factory),
            aws_profiles: Arc::clone(&base.aws_profiles),
            workspace_iac: Arc::clone(&base.workspace_iac),
            workspace_lease: Arc::clone(&base.workspace_lease),
            cloud_pricing: base.cloud_pricing.clone(),
            secret_store: Arc::clone(&base.secret_store),
            entropy: Arc::clone(&base.entropy),
        });
        let fail_state = ServerState::new(failing_services, token.clone(), None);
        let mut fail_watcher = WalWatcherState::default();
        let err = poll_wal_once(&fail_state, &mut fail_watcher)
            .await
            .err()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err.is_retryable(), retryable);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn workspace_v6_five_kind_inbox_cas_delete_wal_and_unique_waf_runs(
) -> Result<(), Box<dyn std::error::Error>> {
    let (app, state, token, dir) = setup_server("v6_inbox");
    let doc = create_sample_doc(&app, &token, "doc_v6_inbox", "V6 Inbox Doc").await;
    let now = now_secs();

    // 1. Pre-document draft proposal (no document row yet for target_document_id = "pre_doc_v6").
    let mut draft_doc = doc.clone();
    draft_doc.meta.id = "pre_doc_v6".to_string();
    draft_doc.meta.title = "Pre Doc Draft".to_string();
    state.services.runtime_runs.create_typed_mcp_proposal(
        p2a_application::CreateTypedMcpProposalRequest {
            proposal_id: "prop_predoc_1".to_string(),
            document_id: "pre_doc_v6".to_string(),
            subtype: p2a_application::ProposalSubtype::GeneratePreview,
            is_pre_document_draft: true,
            base_document_revision: 0,
            base_topology_fingerprint: String::new(),
            proposer_actor: ApprovalActor::McpAgent {
                client: "cursor".to_string(),
            },
            proposed_document: draft_doc,
            diff: json!({"summary": "Generate pre-doc draft"}),
            approval_binding: None,
            engine_version: "mcp/1".to_string(),
            created_at_epoch_secs: now,
            ttl_secs: 600,
        },
    )?;

    // 2. Restore request & Delete request on doc_v6_inbox.
    let versions = state.services.versions.list_versions("doc_v6_inbox")?;
    let ver_id = versions[0].version_id.clone();
    state
        .services
        .runtime_runs
        .create_restore_request_proposal(p2a_application::CreateRestoreRequestProposal {
            proposal_id: "prop_restore_1".to_string(),
            document_id: "doc_v6_inbox".to_string(),
            version_id: ver_id,
            expected_revision: doc.document_revision,
            proposer_actor: ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            approval_binding: None,
            created_at_epoch_secs: now,
            ttl_secs: 600,
        })?;

    state.services.runtime_runs.create_delete_request_proposal(
        p2a_application::CreateDeleteRequestProposal {
            proposal_id: "prop_delete_1".to_string(),
            document_id: "doc_v6_inbox".to_string(),
            expected_revision: doc.document_revision,
            proposer_actor: ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            approval_binding: None,
            created_at_epoch_secs: now,
            ttl_secs: 600,
        },
    )?;

    // 3. Repeated same-second GET /review produces unique waf_* run_ids without PK collision.
    for _ in 0..2 {
        let rev_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/documents/doc_v6_inbox/review")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(rev_resp.status(), StatusCode::OK);
    }

    // 4. Workspace inbox lists all 3 proposals including pre-doc draft.
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/mcp-proposals")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_json = read_json(list_resp).await;
    let items = list_json["proposals"]
        .as_array()
        .ok_or("missing proposals array")?;
    assert_eq!(items.len(), 3);
    assert!(items
        .iter()
        .any(|i| i["proposal_id"] == "prop_predoc_1" && i["is_pre_document_draft"] == true));

    // 5. Discriminated preview for restore_snapshot and delete_impact.
    let restore_prev = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/mcp-proposals/prop_restore_1/preview")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token)
                    .body(Body::empty())?,
            )
            .await?,
    )
    .await;
    assert_eq!(restore_prev["preview_kind"], "restore_snapshot");
    assert!(restore_prev["restore_info"]["version_id"].is_string());

    let delete_prev = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/mcp-proposals/prop_delete_1/preview")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token)
                    .body(Body::empty())?,
            )
            .await?,
    )
    .await;
    assert_eq!(delete_prev["preview_kind"], "delete_impact");
    assert!(delete_prev["proposed_document"].is_null());
    assert_eq!(delete_prev["delete_impact"]["document_id"], "doc_v6_inbox");

    // 6. Seed WAL watcher baseline then test CAS conflict & delete event.
    let mut watcher = WalWatcherState::default();
    let mut rx = state.events_tx.subscribe();
    let _ = poll_wal_once(&state, &mut watcher).await?;
    while rx.try_recv().is_ok() {}

    // Two-step mark_approved (state_revision 0 -> 1) -> stale CAS (99) rejected -> valid approve (state_revision 1) deletes doc.
    let mark_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/mcp-proposals/prop_delete_1/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "decision": "mark_approved",
                        "expected_document_revision": doc.document_revision,
                        "expected_state_revision": 0
                    })
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(mark_resp.status(), StatusCode::OK);

    // Stale expected_state_revision (99) rejected with 409.
    let conflict_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/mcp-proposals/prop_delete_1/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "decision": "approve",
                        "expected_document_revision": doc.document_revision,
                        "expected_state_revision": 99
                    })
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);

    // Valid approve deletes doc_v6_inbox atomically; WAL watcher emits document_deleted.
    let approve_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/mcp-proposals/prop_delete_1/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "decision": "approve",
                        "expected_document_revision": doc.document_revision,
                        "expected_state_revision": 1
                    })
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(approve_resp.status(), StatusCode::OK);
    let approve_json = read_json(approve_resp).await;
    assert_eq!(approve_json["status"], "deleted");
    assert_eq!(approve_json["deleted"], true);

    let emitted = poll_wal_once(&state, &mut watcher).await?;
    assert!(emitted >= 1);
    let mut saw_doc_deleted = false;
    while let Ok(raw) = rx.try_recv() {
        let ev: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
        if ev["event"] == "document_deleted" && ev["data"]["document_id"] == "doc_v6_inbox" {
            saw_doc_deleted = true;
        }
    }
    assert!(saw_doc_deleted, "wal_watcher must emit document_deleted");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

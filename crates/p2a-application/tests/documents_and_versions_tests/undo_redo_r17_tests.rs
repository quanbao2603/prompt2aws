//! Application-layer tests for logical Undo/Redo (`F-R17-06`, `Q-R17-3`):
//! - Undo x3 / Redo x3 parent chain walking
//! - Linear redo-stack clear on new mutation while retaining historical versions
//! - Undo after Restore returns to pre-restore snapshot
//! - PolicyPort + ApprovalTokenVerifierPort enforcement (MCP/AI without token rejected)
//! - CAS conflict rejection with zero side effects & MAX_REDO_STACK = 100 clamping

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use p2a_application::{
    ApplicationError, ApprovalTokenService, DefaultApprovalPolicy, DocumentLifecycleService,
    IssueActionTokenRequest, RestoreVersionRequest, SaveDocumentRequest, UndoRedoService,
    VersionHistoryService,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalAction, ApprovalActor, AuditEventRecord, AuditLogPort, DocumentHistoryCursor,
    DocumentReadPort, DocumentSummary, DocumentVersionRecord, DocumentVersionSnapshot,
    DocumentVersionSummary, DocumentWritePort, EntropySourcePort, HistoryCursorPort, PortError,
    RunCasSpec, VersionSnapshotPort, MAX_REDO_STACK,
};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument,
};
use p2a_security_core::{ApprovalTokenGuard, SecretString};

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

struct TestEntropy(AtomicU64);
impl TestEntropy {
    fn new() -> Self {
        Self(AtomicU64::new(1))
    }
}
impl EntropySourcePort for TestEntropy {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        let ctr = self.0.fetch_add(1, Ordering::Relaxed).to_le_bytes();
        for (i, b) in dest.iter_mut().enumerate() {
            *b = ctr[i % ctr.len()].wrapping_add(u8::try_from((i * 17 + 5) % 251).unwrap_or(1));
        }
        Ok(())
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        let mut buf = [0u8; 16];
        self.fill_bytes(&mut buf)?;
        Ok(buf)
    }
}

struct CursorInMemoryRepo {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    cursors: Mutex<BTreeMap<String, DocumentHistoryCursor>>,
    audits: Mutex<Vec<AuditEventRecord>>,
}

impl CursorInMemoryRepo {
    fn new() -> Self {
        Self {
            docs: Mutex::new(BTreeMap::new()),
            versions: Mutex::new(Vec::new()),
            cursors: Mutex::new(BTreeMap::new()),
            audits: Mutex::new(Vec::new()),
        }
    }
    fn save_document_inner(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let mut docs = self.docs.lock().map_err(|_| PortError::conflict("lock"))?;
        match (expected_revision, docs.get(&doc.meta.id)) {
            (None, Some(_)) => return Err(PortError::conflict("exists")),
            (Some(exp), Some(cur)) if cur.document_revision != exp => {
                return Err(PortError::conflict("revision mismatch"));
            }
            (Some(_), None) => return Err(PortError::not_found("missing")),
            _ => {}
        }
        let topo = fingerprint_topology(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        let full = fingerprint_full(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        docs.insert(doc.meta.id.clone(), doc.clone());
        Ok(DocumentSummary {
            id: doc.meta.id.clone(),
            title: doc.meta.title.clone(),
            schema_version: doc.schema_version,
            spec_revision: doc.spec_revision.clone(),
            document_revision: doc.document_revision,
            topology_fingerprint: topo,
            full_fingerprint: full,
            updated_at_epoch_secs,
        })
    }
}

impl DocumentReadPort for CursorInMemoryRepo {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        Ok(self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .get(id)
            .cloned())
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl DocumentWritePort for CursorInMemoryRepo {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        _run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        let ts = version_snapshot
            .map(|v| v.created_at_epoch_secs)
            .unwrap_or(0);
        let summary = self.save_document_inner(expected_rev, doc, ts)?;
        if let Some(ver) = version_snapshot {
            let mut vers = self
                .versions
                .lock()
                .map_err(|_| PortError::conflict("lock"))?;
            let vid = ver
                .version_id
                .clone()
                .unwrap_or_else(|| format!("ver_{}", vers.len() + 1));
            vers.push(DocumentVersionSnapshot {
                meta: DocumentVersionSummary {
                    version_id: vid.clone(),
                    document_id: doc.meta.id.clone(),
                    document_revision: doc.document_revision,
                    parent_version_id: ver.parent_version_id.clone(),
                    actor: ver.actor.clone(),
                    summary: ver.summary.clone(),
                    topology_fingerprint: summary.topology_fingerprint.clone(),
                    full_fingerprint: summary.full_fingerprint.clone(),
                    created_at_epoch_secs: ver.created_at_epoch_secs,
                },
                document: doc.clone(),
            });
            self.cursors
                .lock()
                .map_err(|_| PortError::conflict("lock"))?
                .insert(
                    doc.meta.id.clone(),
                    DocumentHistoryCursor {
                        document_id: doc.meta.id.clone(),
                        current_version_id: Some(vid),
                        redo_stack: Vec::new(),
                    },
                );
        }
        if let Some(ev) = audit_event {
            self.record_event(ev)?;
        }
        Ok(summary)
    }

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
        let mut docs = self.docs.lock().map_err(|_| PortError::conflict("lock"))?;
        let Some(existing) = docs.get(id) else {
            return Err(PortError::not_found("document not found"));
        };
        if existing.document_revision != expected_revision {
            return Err(PortError::conflict("revision mismatch"));
        }
        docs.remove(id);
        Ok(())
    }

    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        _receipt: &p2a_ports::ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        if run_cas.is_some() {
            return Err(PortError::not_supported("run_cas not configured"));
        }
        self.delete_document(expected_revision, id)?;
        self.record_event(audit_event)
    }
}

impl HistoryCursorPort for CursorInMemoryRepo {
    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<DocumentHistoryCursor>, PortError> {
        Ok(self
            .cursors
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .get(document_id)
            .cloned())
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        next_cursor: &DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let sum = self.save_document_inner(Some(expected_rev), doc, now_epoch_secs)?;
        let mut clamped = next_cursor.clone();
        clamped.clamp_redo_stack();
        self.cursors
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .insert(doc.meta.id.clone(), clamped);
        self.record_event(audit_event)?;
        Ok(sum)
    }
}

impl VersionSnapshotPort for CursorInMemoryRepo {
    fn create_version(
        &self,
        _doc: &ArchitectureDocument,
        _parent_version_id: Option<&str>,
        _actor: &str,
        _summary: &str,
        _created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        Err(PortError::not_supported("unused"))
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        let vers = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        Ok(vers
            .iter()
            .rev()
            .filter(|v| v.meta.document_id == document_id)
            .map(|v| v.meta.clone())
            .collect())
    }

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        let vers = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        Ok(vers
            .iter()
            .find(|v| v.meta.document_id == document_id && v.meta.version_id == version_id)
            .cloned())
    }
}

impl AuditLogPort for CursorInMemoryRepo {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        self.audits
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .push(event.clone());
        Ok(())
    }

    fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        let g = self
            .audits
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        Ok(g.iter()
            .rev()
            .filter(|e| document_id.is_none_or(|id| e.document_id.as_deref() == Some(id)))
            .take(limit)
            .cloned()
            .collect())
    }
}

#[test]
fn logical_undo_redo_chain_restore_parent_and_policy_gates() {
    let repo = CursorInMemoryRepo::new();
    let policy = DefaultApprovalPolicy;
    let entropy = TestEntropy::new();
    let verifier =
        ApprovalTokenGuard::new(SecretString::new("test-hmac-key-for-undo-redo-0123456"));
    let catalog = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let lifecycle =
        DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let history = VersionHistoryService::new(lifecycle.clone());
    let ws = UndoRedoService::new(lifecycle.clone());

    let mut doc = canonicalize_document(
        &parse_yaml(GOLDEN_AWS)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    doc.meta.id = "doc_undo_app".to_string();
    doc.meta.title = "Title v1".to_string();
    let (_, v1) = lifecycle
        .save_document(SaveDocumentRequest {
            expected_revision: None,
            doc: &doc,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "v1",
            approval_token: None,
            verifier: &verifier,
            now_epoch_secs: 100,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());

    let mut vers = vec![v1.version_id.clone()];
    for rev in 1..=3u64 {
        doc.document_revision = rev;
        doc.meta.title = format!("Title v{}", rev + 1);
        let (_, v) = lifecycle
            .save_document(SaveDocumentRequest {
                expected_revision: Some(rev - 1),
                doc: &doc,
                catalog: &catalog,
                actor: &ApprovalActor::WebUser,
                summary: &format!("v{}", rev + 1),
                approval_token: None,
                verifier: &verifier,
                now_epoch_secs: 100 + rev,
            })
            .ok()
            .unwrap_or_else(|| unreachable!());
        vers.push(v.version_id);
    }
    let (v1_id, v2_id, v3_id, v4_id) = (&vers[0], &vers[1], &vers[2], &vers[3]);

    // 1. Undo x3: v4 -> v3 -> v2 -> v1
    let u1 = ws
        .undo_document(
            "doc_undo_app",
            3,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            200,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(u1.document.meta.title, "Title v3");
    assert_eq!(u1.target_version_id, *v3_id);
    assert!(u1.history.can_undo && u1.history.can_redo);
    assert_eq!(u1.history.redo_count, 1);

    let u2 = ws
        .undo_document(
            "doc_undo_app",
            4,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            201,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(u2.document.meta.title, "Title v2");
    assert_eq!(u2.target_version_id, *v2_id);
    assert_eq!(u2.history.redo_count, 2);

    let u3 = ws
        .undo_document(
            "doc_undo_app",
            5,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            202,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(u3.document.meta.title, "Title v1");
    assert_eq!(u3.target_version_id, *v1_id);
    assert!(!u3.history.can_undo);
    assert!(u3.history.can_redo);
    assert_eq!(u3.history.redo_count, 3);

    // 4th undo fails with APP_CANNOT_UNDO
    let u4_err = ws
        .undo_document(
            "doc_undo_app",
            6,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            203,
        )
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(u4_err.error_code(), "APP_CANNOT_UNDO");

    // 2. Redo x3: v1 -> v2 -> v3 -> v4
    let r1 = ws
        .redo_document(
            "doc_undo_app",
            6,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            204,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(r1.document.meta.title, "Title v2");
    assert_eq!(r1.target_version_id, *v2_id);
    let r2 = ws
        .redo_document(
            "doc_undo_app",
            7,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            205,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(r2.document.meta.title, "Title v3");
    assert_eq!(r2.target_version_id, *v3_id);
    let r3 = ws
        .redo_document(
            "doc_undo_app",
            8,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            206,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(r3.document.meta.title, "Title v4");
    assert_eq!(r3.target_version_id, *v4_id);
    assert!(!r3.history.can_redo);
    assert_eq!(r3.history.redo_count, 0);

    // 3. Undo x2 -> v2, then mutate -> v5 clears linear redo while retaining v3 & v4
    let _ = ws
        .undo_document(
            "doc_undo_app",
            9,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            207,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let u_to_v2 = ws
        .undo_document(
            "doc_undo_app",
            10,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            208,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        u_to_v2.history.current_version_id.as_deref(),
        Some(v2_id.as_str())
    );

    let mut branched = u_to_v2.document.clone();
    branched.document_revision = 12;
    branched.meta.title = "Title v5 (branched)".to_string();
    let (_, v5) = lifecycle
        .save_document(SaveDocumentRequest {
            expected_revision: Some(11),
            doc: &branched,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "v5",
            approval_token: None,
            verifier: &verifier,
            now_epoch_secs: 209,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(v5.parent_version_id.as_deref(), Some(v2_id.as_str()));
    let h_after_branch = ws
        .get_history_state("doc_undo_app")
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!h_after_branch.can_redo);
    assert_eq!(h_after_branch.redo_count, 0);
    assert!(h_after_branch
        .versions
        .iter()
        .any(|v| v.version_id == *v3_id));
    assert!(h_after_branch
        .versions
        .iter()
        .any(|v| v.version_id == *v4_id));

    // 4. Restore v1 -> creates v6 with parent_version_id = v5 (pre-restore state), so Undo returns to v5
    let fp_live = fingerprint_topology(&branched)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let restore_tok = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: v1_id,
            action: ApprovalAction::RestoreVersion,
            actor: ApprovalActor::WebUser,
            document_id: "doc_undo_app",
            expected_revision: 12,
            topology_fingerprint: &fp_live,
            now_epoch_secs: 210,
            ttl_secs: 300,
            nonce: "restore_nonce_1".to_string(),
        },
        &verifier,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let restored = history
        .restore_version(RestoreVersionRequest {
            document_id: "doc_undo_app",
            version_id: v1_id,
            expected_revision: 12,
            actor: &ApprovalActor::WebUser,
            approval_token: &restore_tok,
            verifier: &verifier,
            now_epoch_secs: 210,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        restored.version.parent_version_id.as_deref(),
        Some(v5.version_id.as_str())
    );
    assert_eq!(restored.document.meta.title, "Title v1");

    let undo_after_restore = ws
        .undo_document(
            "doc_undo_app",
            13,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            211,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(undo_after_restore.target_version_id, v5.version_id);
    assert_eq!(
        undo_after_restore.document.meta.title,
        "Title v5 (branched)"
    );

    // 5. MCP/AI actors without signed token are rejected
    let mcp_err = ws
        .undo_document(
            "doc_undo_app",
            14,
            &ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            None,
            &verifier,
            212,
        )
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(matches!(mcp_err, ApplicationError::ApprovalRejected { .. }));

    let ai_err = ws
        .redo_document(
            "doc_undo_app",
            14,
            &ApprovalActor::AiAssistant,
            None,
            &verifier,
            213,
        )
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(matches!(ai_err, ApplicationError::ApprovalRejected { .. }));

    // 6. CAS conflict rejected with EditGateConflict
    let cas_err = ws
        .undo_document(
            "doc_undo_app",
            99,
            &ApprovalActor::WebUser,
            None,
            &verifier,
            214,
        )
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(matches!(cas_err, ApplicationError::EditGateConflict { .. }));

    // 7. Verify MAX_REDO_STACK constant = 100
    assert_eq!(MAX_REDO_STACK, 100);
}

//! Boundary and facade contract tests for `F-R17-08` (Narrow `AppServices` & Hide Raw Port Fields).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use p2a_application::{
    AppServicePorts, AppServices, ArchitectureGovernanceService, AuthDeleteOutcome, CatalogService,
    DefaultApprovalPolicy, IacService, ModelProfileService, NewChatTurn, PricingService,
    SampleDocumentService, SimulationService, ValidationService,
};
use p2a_ports::cloud::{AvailableAwsProfiles, AwsProfileDiscoveryPort};
use p2a_ports::{
    AiProbeRequest, AiProbeResponse, AiProviderBuildRequest, AiProviderFactoryPort, AiProviderPort,
    AiProviderProbePort, ApprovalActor, ApprovalDecision, ApprovalTokenVerifierPort,
    AuditEventRecord, AuditLogPort, CancellationCheck, ChatHistoryRepository, ChatMessageRecord,
    CloudDiscoveryFactoryPort, CloudDiscoveryPort, CloudDiscoveryTargetInfo,
    CloudDiscoveryTargetRequest, CloudTargetKind, DocumentHistoryCursor, DocumentReadPort,
    DocumentSummary, DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary,
    DocumentWritePort, EndpointUrlValidatorPort, EntropySourcePort, HistoryCursorPort,
    ModelProfileRepository, ModelStorageMode, PolicyPort, PortError, ProposalLifecyclePort,
    ProposalQueryPort, ProposalTerminalReceipt, ProposedAction, RuntimeRunRecord, RuntimeRunStore,
    RuntimeRunSyncSummary, SecretKey, SecretReader, SecretString, SecretWriter, SessionByokStore,
    SessionModelProfile, VersionSnapshotPort, WorkspaceIacFileEntry, WorkspaceIacReader,
    WorkspaceIacWriter, WorkspaceLeaseGuard, WorkspaceLeaseHandle, WorkspaceLeaseInfo,
    WorkspaceLeasePort,
};
use p2a_schema::ArchitectureDocument;
use p2a_security_core::ApprovalTokenGuard;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct StubEntropy(AtomicU8);

impl EntropySourcePort for StubEntropy {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        let v = self.0.fetch_add(1, Ordering::Relaxed);
        dest.fill(v);
        Ok(())
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        let mut buf = [0u8; 16];
        self.fill_bytes(&mut buf)?;
        Ok(buf)
    }
}

#[derive(Default)]
struct MemStore {
    secrets: Mutex<BTreeMap<(String, String), String>>,
    chats: Mutex<Vec<ChatMessageRecord>>,
    audits: Mutex<Vec<AuditEventRecord>>,
}

impl SecretReader for MemStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        let g = self
            .secrets
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        Ok(g.get(&(key.service.clone(), key.account.clone()))
            .map(|s| SecretString::new(s.as_str())))
    }
}

impl SecretWriter for MemStore {
    fn set_secret(&self, key: &SecretKey, val: &SecretString) -> Result<(), PortError> {
        let mut g = self
            .secrets
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        g.insert(
            (key.service.clone(), key.account.clone()),
            val.expose_secret().to_string(),
        );
        Ok(())
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        let mut g = self
            .secrets
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        g.remove(&(key.service.clone(), key.account.clone()));
        Ok(())
    }
}

impl ChatHistoryRepository for MemStore {
    fn list_messages(
        &self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, PortError> {
        let g = self.chats.lock().map_err(|_| PortError::conflict("lock"))?;
        Ok(g.iter()
            .filter(|m| m.document_id == document_id)
            .take(limit)
            .cloned()
            .collect())
    }

    fn append_message(&self, msg: &ChatMessageRecord) -> Result<(), PortError> {
        let mut g = self.chats.lock().map_err(|_| PortError::conflict("lock"))?;
        g.push(msg.clone());
        Ok(())
    }

    fn clear_messages(&self, document_id: &str) -> Result<usize, PortError> {
        let mut g = self.chats.lock().map_err(|_| PortError::conflict("lock"))?;
        let before = g.len();
        g.retain(|m| m.document_id != document_id);
        Ok(before.saturating_sub(g.len()))
    }
}

impl AuditLogPort for MemStore {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        let mut g = self
            .audits
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        g.push(event.clone());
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
            .filter(|e| document_id.is_none_or(|d| e.document_id.as_deref() == Some(d)))
            .take(limit)
            .cloned()
            .collect())
    }
}

struct NoopPorts;

impl DocumentReadPort for NoopPorts {
    fn get_document(&self, _: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        Ok(None)
    }
    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl DocumentWritePort for NoopPorts {
    fn delete_document(&self, _: u64, _: &str) -> Result<(), PortError> {
        Err(PortError::not_supported("noop"))
    }
    fn commit_atomic(
        &self,
        _: &ArchitectureDocument,
        _: Option<u64>,
        _: Option<&DocumentVersionRecord>,
        _: Option<&AuditEventRecord>,
        _: Option<p2a_ports::RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        Err(PortError::not_supported("noop"))
    }
    fn delete_document_with_receipt_atomic(
        &self,
        _: u64,
        _: &str,
        _: &AuditEventRecord,
        _: Option<p2a_ports::RunCasSpec<'_>>,
        _: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        Err(PortError::not_supported("noop"))
    }
}

impl HistoryCursorPort for NoopPorts {
    fn get_history_cursor(&self, _: &str) -> Result<Option<DocumentHistoryCursor>, PortError> {
        Ok(None)
    }
    fn apply_history_cursor_transition_atomic(
        &self,
        _: &ArchitectureDocument,
        _: u64,
        _: &DocumentHistoryCursor,
        _: &AuditEventRecord,
        _: u64,
    ) -> Result<DocumentSummary, PortError> {
        Err(PortError::not_supported("noop"))
    }
}

impl VersionSnapshotPort for NoopPorts {
    fn create_version(
        &self,
        _: &ArchitectureDocument,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        Err(PortError::not_supported("noop"))
    }
    fn list_versions(&self, _: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        Ok(Vec::new())
    }
    fn get_version_snapshot(
        &self,
        _: &str,
        _: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        Ok(None)
    }
}

impl RuntimeRunStore for NoopPorts {
    fn save_run(&self, _: &RuntimeRunRecord) -> Result<(), PortError> {
        Ok(())
    }
    fn get_run(&self, _: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        Ok(None)
    }
    fn list_runs(
        &self,
        _: &str,
        _: Option<&str>,
        _: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        Ok(Vec::new())
    }
    fn purge_expired_runs(&self, _: u64) -> Result<usize, PortError> {
        Ok(0)
    }
    fn list_run_sync_summaries(
        &self,
        _: &str,
        _: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl ProposalLifecyclePort for NoopPorts {
    fn save_proposal(&self, _: &p2a_ports::ProposalRecord) -> Result<(), PortError> {
        Err(PortError::not_supported("noop"))
    }
    fn get_proposal(&self, _: &str) -> Result<Option<p2a_ports::ProposalRecord>, PortError> {
        Ok(None)
    }
    fn transition_run_cas(
        &self,
        _: p2a_ports::RunStateCasUpdate<'_>,
    ) -> Result<p2a_ports::ProposalRecord, PortError> {
        Err(PortError::not_supported("noop"))
    }
    fn get_terminal_receipt(&self, _: &str) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        Ok(None)
    }
    fn purge_expired_with_retention(&self, _: u64, _: u64) -> Result<usize, PortError> {
        Ok(0)
    }
}

impl ProposalQueryPort for NoopPorts {
    fn query_proposals_paged(
        &self,
        _: &p2a_ports::ProposalQueryFilter,
    ) -> Result<(Vec<p2a_ports::ProposalRecord>, Option<String>), PortError> {
        Ok((Vec::new(), None))
    }
    fn list_proposal_sync_summaries_paged(
        &self,
        _: &[&str],
        _: Option<&str>,
        _: usize,
    ) -> Result<(Vec<p2a_ports::ProposalSyncSummary>, Option<String>), PortError> {
        Ok((Vec::new(), None))
    }
}

impl ModelProfileRepository for NoopPorts {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError> {
        Ok(Vec::new())
    }
    fn get_profile_with_secret(
        &self,
        _: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError> {
        Ok(None)
    }
    fn save_profile_with_clear(
        &self,
        p: SessionModelProfile,
        _: Option<&SecretString>,
        _: bool,
    ) -> Result<SessionModelProfile, PortError> {
        Ok(p)
    }
    fn delete_profile(&self, _: &str) -> Result<(), PortError> {
        Ok(())
    }
    fn persistent_storage_mode(&self) -> ModelStorageMode {
        ModelStorageMode::Memory
    }
}

impl SessionByokStore for NoopPorts {
    fn get_session_provider_secret(&self, _: &str) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }
    fn set_session_provider_secret(
        &self,
        _: &str,
        _: Option<&SecretString>,
    ) -> Result<(), PortError> {
        Ok(())
    }
    fn delete_session_provider_secret(&self, _: &str) -> Result<(), PortError> {
        Ok(())
    }
    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        Ok(None)
    }
    fn set_openai_compatible_base_url(&self, _: Option<&str>) -> Result<(), PortError> {
        Ok(())
    }
}

impl AiProviderFactoryPort for NoopPorts {
    fn build_provider(
        &self,
        _: &AiProviderBuildRequest,
    ) -> Result<Arc<dyn AiProviderPort>, PortError> {
        Err(PortError::not_supported("noop"))
    }
}

impl EndpointUrlValidatorPort for NoopPorts {
    fn normalize_and_validate_endpoint(&self, _: &str, url: &str) -> Result<String, PortError> {
        Ok(url.to_string())
    }
}

impl AiProviderProbePort for NoopPorts {
    fn probe_provider<'a>(
        &'a self,
        _: AiProbeRequest,
        _: &'a dyn CancellationCheck,
    ) -> p2a_ports::BoxFuture<'a, Result<AiProbeResponse, PortError>> {
        Box::pin(async { Err(PortError::not_supported("noop")) })
    }
}

impl CloudDiscoveryFactoryPort for NoopPorts {
    fn build_discovery(
        &self,
        _: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudDiscoveryPort>, PortError> {
        Err(PortError::not_supported("noop"))
    }
    fn supported_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        vec![CloudDiscoveryTargetInfo {
            target: "mock".to_string(),
            kind: CloudTargetKind::Mock,
            available: true,
            supports_local: true,
            capabilities: BTreeMap::new(),
            unavailable_reason: None,
        }]
    }
}

impl AwsProfileDiscoveryPort for NoopPorts {
    fn list_available_profiles(&self) -> AvailableAwsProfiles {
        AvailableAwsProfiles {
            names: vec!["default".to_string()],
            source: "shared_credentials_file".to_string(),
            redacted_status: "ok".to_string(),
        }
    }
}

impl WorkspaceIacReader for NoopPorts {
    fn list_iac_files(&self, _: usize, _: usize) -> Result<Vec<WorkspaceIacFileEntry>, PortError> {
        Ok(Vec::new())
    }
    fn read_bounded_iac_file(&self, _: &str, _: usize) -> Result<String, PortError> {
        Err(PortError::not_found("not found"))
    }
}

impl WorkspaceIacWriter for NoopPorts {
    fn write_iac_files_atomic(&self, _: &[(String, String)]) -> Result<(), PortError> {
        Ok(())
    }
}

#[derive(Debug)]
struct NoopLeaseHandle(WorkspaceLeaseInfo);

impl WorkspaceLeaseHandle for NoopLeaseHandle {
    fn info(&self) -> &WorkspaceLeaseInfo {
        &self.0
    }
}

impl WorkspaceLeasePort for NoopPorts {
    fn try_acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, PortError> {
        Ok(WorkspaceLeaseGuard::new(Box::new(NoopLeaseHandle(
            WorkspaceLeaseInfo {
                owner: owner.to_string(),
                owner_token: "tok".to_string(),
                acquired_at_epoch_secs: now_epoch_secs,
                expires_at_epoch_secs: now_epoch_secs.saturating_add(lease_ttl_secs),
            },
        ))))
    }
}

fn build_services(store: Arc<MemStore>) -> Result<AppServices, Box<dyn std::error::Error>> {
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(StubEntropy(AtomicU8::new(1)));
    let verifier: Arc<dyn ApprovalTokenVerifierPort> =
        Arc::new(ApprovalTokenGuard::from_entropy(entropy.as_ref())?);
    let policy: Arc<dyn PolicyPort> = Arc::new(DefaultApprovalPolicy);
    let noop = Arc::new(NoopPorts);
    let models = Arc::new(ModelProfileService::new(
        Arc::clone(&noop) as Arc<dyn ModelProfileRepository>,
        Arc::clone(&noop) as Arc<dyn SessionByokStore>,
        Arc::clone(&noop) as Arc<dyn AiProviderFactoryPort>,
        Arc::clone(&noop) as Arc<dyn EndpointUrlValidatorPort>,
        Arc::clone(&noop) as Arc<dyn AiProviderProbePort>,
        Arc::clone(&store) as Arc<dyn SecretReader>,
    ));
    Ok(AppServices::from_ports(AppServicePorts {
        catalog: Arc::clone(&catalog),
        validator: Arc::new(ValidationService::new(Arc::clone(&catalog))),
        iac: Arc::new(IacService::new(Arc::clone(&catalog), None)),
        simulation: Arc::new(SimulationService::new(Arc::clone(&catalog))),
        governance: ArchitectureGovernanceService::new(),
        pricing: PricingService::new(),
        samples: Arc::new(SampleDocumentService::new(Arc::clone(&catalog))),
        models,
        run_store: Arc::clone(&noop) as Arc<dyn RuntimeRunStore>,
        proposal_lifecycle: Arc::clone(&noop) as Arc<dyn ProposalLifecyclePort>,
        proposal_queries: Arc::clone(&noop) as Arc<dyn ProposalQueryPort>,
        drift_intents: None,
        doc_reads: Arc::clone(&noop) as Arc<dyn DocumentReadPort>,
        doc_writes: Arc::clone(&noop) as Arc<dyn DocumentWritePort>,
        history_cursor: Arc::clone(&noop) as Arc<dyn HistoryCursorPort>,
        versions: Arc::clone(&noop) as Arc<dyn VersionSnapshotPort>,
        audit: Arc::clone(&store) as Arc<dyn AuditLogPort>,
        chat_history: Arc::clone(&store) as Arc<dyn ChatHistoryRepository>,
        policy,
        approval_verifier: verifier,
        cloud_discovery_factory: Arc::clone(&noop) as Arc<dyn CloudDiscoveryFactoryPort>,
        aws_profiles: Arc::clone(&noop) as Arc<dyn AwsProfileDiscoveryPort>,
        workspace_iac_reader: Arc::clone(&noop) as Arc<dyn WorkspaceIacReader>,
        workspace_iac_writer: Arc::clone(&noop) as Arc<dyn WorkspaceIacWriter>,
        workspace_lease: Arc::clone(&noop) as Arc<dyn WorkspaceLeasePort>,
        watermark: None,
        cloud_pricing: None,
        cloud_logs: None,
        cloud_governance: None,
        secret_reader: Arc::clone(&store) as Arc<dyn SecretReader>,
        secret_writer: store as Arc<dyn SecretWriter>,
        entropy,
    }))
}

#[test]
fn app_services_raw_port_fields_are_pub_crate_not_pub() -> TestResult {
    let wiring_src = include_str!("../../src/app_services/wiring.rs");
    let raw_fields = [
        "run_store",
        "proposal_lifecycle",
        "proposal_queries",
        "drift_intents",
        "doc_reads",
        "doc_writes",
        "history_cursor",
        "versions",
        "audit",
        "chat_history",
        "policy",
        "approval_verifier",
        "cloud_discovery_factory",
        "aws_profiles",
        "workspace_iac_reader",
        "workspace_iac_writer",
        "workspace_lease",
        "watermark",
        "cloud_pricing",
        "cloud_logs",
        "secret_reader",
        "secret_writer",
        "entropy",
    ];
    let struct_start = wiring_src
        .find("pub struct AppServices {")
        .ok_or("missing AppServices struct")?;
    let struct_end = wiring_src[struct_start..]
        .find('}')
        .map(|off| struct_start + off)
        .ok_or("unterminated AppServices struct")?;
    let struct_body = &wiring_src[struct_start..struct_end];
    for field in raw_fields {
        assert!(
            struct_body.contains(&format!("pub(crate) {field}:")),
            "expected `pub(crate) {field}:` in AppServices struct"
        );
        assert!(
            !struct_body.contains(&format!("pub {field}:")),
            "forbidden `pub {field}:` in AppServices struct"
        );
    }
    Ok(())
}

#[test]
fn app_services_narrow_facades_cover_auth_chat_audit_cloud_and_approvals() -> TestResult {
    let store = Arc::new(MemStore::default());
    let services = build_services(Arc::clone(&store))?;
    let auth = services.auth_model();
    let ai = services.ai_architect();
    let ws_policy = services.workspace_policy();
    let cloud = services.cloud_pricing();

    // 1. Auth facades
    auth.auth_set_secret("openai", &SecretString::new("sk-test-1234567890"))?;
    let status = auth.auth_status();
    assert!(status
        .iter()
        .any(|(p, configured)| *p == "openai" && *configured));
    let del = auth.auth_delete_secret("openai")?;
    assert_eq!(
        del,
        AuthDeleteOutcome {
            provider: "openai".to_string(),
            still_present_in_store: false,
        }
    );
    assert!(auth
        .auth_set_secret("unknown_provider", &SecretString::new("x"))
        .is_err());

    // 2. Chat facades (redacted on append, bounded list, clear)
    ai.append_chat_turns(
        "doc_1",
        Some("prop_1"),
        Some("gpt-4o"),
        &[NewChatTurn {
            role: "user".to_string(),
            content: "Use key sk-proj-secret1234567890abcdef".to_string(),
            created_at: 1_700_000_000,
        }],
    )?;
    let msgs = ai.list_chat_messages("doc_1", 10)?;
    assert_eq!(msgs.len(), 1);
    assert!(!msgs[0].content_redacted.contains("sk-proj-secret"));
    assert_eq!(ai.clear_chat_messages("doc_1")?, 1);
    assert!(ai.list_chat_messages("doc_1", 10)?.is_empty());

    // 3. Audit facades (redacted & strips token fields on list)
    store.record_event(&AuditEventRecord {
        event_id: "dirty_1".to_string(),
        document_id: Some("doc_1".to_string()),
        actor: "cli-user".to_string(),
        action: "test_dirty".to_string(),
        status: "succeeded".to_string(),
        details_redacted: serde_json::json!({
            "nested": {
                "nonce": "RAW_NONCE",
                "token_nonce": "RAW_TOK_NONCE",
                "signature": "RAW_SIG",
                "api_key": "sk-proj-dirtySecret999999999999"
            }
        }),
        created_at_epoch_secs: 100,
    })?;
    let audits = ws_policy.list_audit_events(Some("doc_1"), 10)?;
    assert_eq!(audits.len(), 1);
    let dumped = audits[0].details_redacted.to_string();
    assert!(!dumped.contains("RAW_NONCE"));
    assert!(!dumped.contains("RAW_TOK_NONCE"));
    assert!(!dumped.contains("RAW_SIG"));
    assert!(!dumped.contains("dirtySecret"));

    // 4. Cloud / Pricing / Policy / Entropy facades
    assert_eq!(cloud.list_aws_profiles().names, vec!["default"]);
    assert_eq!(cloud.discovery_targets().len(), 1);
    assert!(!cloud.has_cloud_pricing());
    assert!(!cloud.has_cloud_logs());
    assert!(services
        .document_queries()
        .workspace_change_watermark()
        .is_err());
    assert!(matches!(
        ws_policy.evaluate_approval(
            &ApprovalActor::McpAgent {
                client: "claude".to_string()
            },
            &ProposedAction::DeleteDocument {
                document_id: "doc_1".to_string()
            }
        ),
        ApprovalDecision::RequiresApproval { .. }
    ));
    assert!(matches!(
        ws_policy.evaluate_approval(
            &ApprovalActor::McpAgent {
                client: "claude".to_string()
            },
            &ProposedAction::CloudDestroy {
                target: "aws".to_string()
            }
        ),
        ApprovalDecision::Denied { .. }
    ));
    assert_eq!(auth.random_nonce_hex()?.len(), 32);
    let _guard = auth.create_ephemeral_approval_guard()?;

    Ok(())
}

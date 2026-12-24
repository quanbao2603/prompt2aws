//! Contract tests for Wave S2-B2 (`S2-2`, `S2-3`, `S2-4`, `S2-7`) pure application services.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use p2a_application::{
    build_autofix_proposal_preview, prepare_wire_patch_proposal, ApplicationError,
    ArchitectureGovernanceService, AuditSequenceCounter, AuditTrailService, CatalogAdminService,
    CatalogService, CreateWaiverRequest, DocumentImportService, ExportFormat, ExportOptionsParser,
    GovernanceReportService, ImportYamlOrJsonRequest, LruLayoutCache, McpPolicyRequest,
    MultipageBundleExportService, MultipageBundleRequest, PrepareWirePatchProposalRequest,
    RemoveWaiverRequest, RuntimeHandoffService, StickyPolicyStatus, ToolCapabilityDescriptor,
    ToolCatalogView, WaiverService, WirePatchProposalOutcome, WorkspaceChangeWatchService,
    WorkspacePolicyService, WorkspaceWatchPollOutcome, WorkspaceWatchPollState,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalActor, AuditEventRecord, AuditLogPort, CatalogArchiveSyncPort, CatalogSyncResult,
    EntropySourcePort, NeverCancelled, PortError, PortErrorCategory, WorkspaceFileReadPort,
    WorkspaceRuntimeDescriptor, WorkspaceRuntimeDescriptorPort, WorkspaceWaiverPort,
    WorkspaceWaiverRecord, WorkspaceWatermarkPort,
};
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::{parse_yaml, ArchitectureDocument};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SAMPLE_YAML: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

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
struct InMemoryWorkspace {
    files: Mutex<BTreeMap<String, String>>,
    waivers: Mutex<BTreeMap<String, Vec<WorkspaceWaiverRecord>>>,
    audits: Mutex<Vec<AuditEventRecord>>,
    descriptor: Mutex<Option<WorkspaceRuntimeDescriptor>>,
    watermark: Mutex<(u64, u64)>,
}

impl WorkspaceFileReadPort for InMemoryWorkspace {
    fn read_bounded_rel_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError> {
        let g = self
            .files
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        let Some(raw) = g.get(rel_path) else {
            return Err(PortError::not_found(format!("missing file '{rel_path}'")));
        };
        if raw.len() > max_bytes {
            return Err(PortError::invalid_input("file exceeds max_bytes"));
        }
        Ok(raw.clone())
    }

    fn exists_no_symlink(&self, rel_path: &str) -> Result<bool, PortError> {
        let g = self
            .files
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        Ok(g.contains_key(rel_path))
    }
}

impl WorkspaceWaiverPort for InMemoryWorkspace {
    fn load_waivers(
        &self,
        rel_path: &str,
    ) -> Result<(bool, Vec<WorkspaceWaiverRecord>), PortError> {
        let g = self
            .waivers
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        match g.get(rel_path) {
            Some(list) => Ok((true, list.clone())),
            None => Ok((false, Vec::new())),
        }
    }

    fn save_waivers_atomic(
        &self,
        rel_path: &str,
        waivers: &[WorkspaceWaiverRecord],
    ) -> Result<(), PortError> {
        let mut g = self
            .waivers
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        g.insert(rel_path.to_string(), waivers.to_vec());
        Ok(())
    }
}

impl AuditLogPort for InMemoryWorkspace {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        let mut g = self
            .audits
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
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
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        Ok(g.iter()
            .filter(|e| document_id.is_none_or(|d| e.document_id.as_deref() == Some(d)))
            .take(limit)
            .cloned()
            .collect())
    }
}

impl WorkspaceRuntimeDescriptorPort for InMemoryWorkspace {
    fn write_descriptor(&self, descriptor: &WorkspaceRuntimeDescriptor) -> Result<(), PortError> {
        let mut g = self
            .descriptor
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        *g = Some(descriptor.clone());
        Ok(())
    }

    fn read_descriptor(&self) -> Result<Option<WorkspaceRuntimeDescriptor>, PortError> {
        let g = self
            .descriptor
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        Ok(g.clone())
    }

    fn cleanup_descriptor(&self, expected_instance_id: &str) -> Result<(), PortError> {
        let mut g = self
            .descriptor
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        if g.as_ref()
            .is_some_and(|d| d.instance_id == expected_instance_id)
        {
            *g = None;
        }
        Ok(())
    }
}

impl WorkspaceWatermarkPort for InMemoryWorkspace {
    fn workspace_change_watermark(&self) -> Result<(u64, u64), PortError> {
        let g = self
            .watermark
            .lock()
            .map_err(|e| PortError::invalid_input(e.to_string()))?;
        Ok(*g)
    }
}

struct StubArchiveSyncPort {
    catalog: CatalogRegistry,
}

impl CatalogArchiveSyncPort for StubArchiveSyncPort {
    fn sync_from_archive_bytes(
        &self,
        archive_bytes: &[u8],
    ) -> Result<CatalogSyncResult, PortError> {
        if archive_bytes.is_empty() {
            return Err(PortError::invalid_input("empty archive"));
        }
        let gen = self.catalog.catalog().clone();
        Ok(CatalogSyncResult {
            total_icons: gen.icons.len(),
            svg_assets_count: 1,
            archive_sha256: "deadbeef".to_string(),
            content_hash: gen.content_hash.clone(),
            release_date: Some("2026-01-01".to_string()),
            cache_location: "mem://icons".to_string(),
            asset_mode: "metadata-only".to_string(),
            unchanged: false,
            catalog: gen,
            assets: BTreeMap::new(),
        })
    }
}

#[test]
fn s2_4_workspace_policy_accepts_injected_tool_catalog_view_and_tracks_tamper() -> TestResult {
    let custom_catalog = ToolCatalogView::new(
        ["alpha"],
        ["reader", "admin"],
        "admin",
        vec![
            ToolCapabilityDescriptor {
                name: "custom_read".to_string(),
                toolsets: BTreeSet::from(["alpha".to_string()]),
                profiles: BTreeSet::from(["reader".to_string()]),
                mutates_workspace_or_db: false,
            },
            ToolCapabilityDescriptor {
                name: "custom_write".to_string(),
                toolsets: BTreeSet::from(["alpha".to_string()]),
                profiles: BTreeSet::new(),
                mutates_workspace_or_db: true,
            },
        ],
    );
    let ws = Arc::new(InMemoryWorkspace::default());
    let svc = WorkspacePolicyService::new();
    let req = McpPolicyRequest::unrestricted_for(&custom_catalog);

    let absent = svc.refresh_sticky_policy(ws.as_ref(), &req, &custom_catalog, None);
    assert_eq!(absent.status, StickyPolicyStatus::Absent);
    assert!(absent
        .effective_policy
        .effective_tools
        .contains("custom_write"));

    ws.files.lock().map_err(|e| e.to_string())?.insert(
        ".prompt2aws/mcp-policy.yaml".to_string(),
        "schema_version: 1\nmcp:\n  enforce_read_only: true\n  allowed_profiles:\n    - reader\n"
            .to_string(),
    );
    let active = svc.refresh_sticky_policy(ws.as_ref(), &req, &custom_catalog, Some(&absent));
    assert_eq!(active.status, StickyPolicyStatus::Active);
    assert!(!active.failed_closed);
    assert!(active
        .effective_policy
        .effective_tools
        .contains("custom_read"));
    assert!(!active
        .effective_policy
        .effective_tools
        .contains("custom_write"));

    // Corrupting the file MUST force FailedClosed with empty effective_tools.
    ws.files.lock().map_err(|e| e.to_string())?.insert(
        ".prompt2aws/mcp-policy.yaml".to_string(),
        "invalid: [unclosed".to_string(),
    );
    let corrupted = svc.refresh_sticky_policy(ws.as_ref(), &req, &custom_catalog, Some(&active));
    assert_eq!(corrupted.status, StickyPolicyStatus::FailedClosed);
    assert!(corrupted.failed_closed);
    assert!(corrupted.effective_policy.effective_tools.is_empty());
    Ok(())
}

#[test]
fn s2_4_runtime_handoff_returns_structured_target_without_ui_fragments() -> TestResult {
    let ws = Arc::new(InMemoryWorkspace::default());
    let ws_id = p2a_application::compute_workspace_id_hash("C:/work/proj");
    ws.write_descriptor(&WorkspaceRuntimeDescriptor {
        schema_version: 1,
        workspace_id: ws_id,
        pid: 999,
        instance_id: "srv-abc".to_string(),
        host: "127.0.0.1".to_string(),
        port: 47831,
        web_url: "http://127.0.0.1:47831".to_string(),
        mcp_http_enabled: false,
        started_at_epoch_secs: 1_700_000_000,
    })?;

    let handoff = RuntimeHandoffService::new(Some(ws));
    let target = handoff
        .prepare_web_handoff(Some("doc_arch"), Some("page_main"), Some("prop_1"))?
        .ok_or("expected handoff target")?;
    assert_eq!(target.base_url, "http://127.0.0.1:47831");
    assert!(!target.base_url.contains("#doc="));
    assert_eq!(target.doc_id.as_deref(), Some("doc_arch"));
    assert_eq!(target.page_id.as_deref(), Some("page_main"));
    assert_eq!(target.proposal_id.as_deref(), Some("prop_1"));
    assert!(handoff
        .prepare_web_handoff(None, Some("page_main"), None)
        .is_err());
    Ok(())
}

#[test]
fn s2_7_waiver_watch_report_bundle_and_catalog_admin_services_work_end_to_end() -> TestResult {
    let ws = Arc::new(InMemoryWorkspace::default());
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(StubEntropy(AtomicU8::new(1)));
    let audit_trail = Arc::new(AuditTrailService::new(
        Arc::clone(&ws) as Arc<dyn AuditLogPort>,
        Arc::clone(&entropy),
    ));
    let counter_a = AuditSequenceCounter::new();
    let id1 = counter_a.next_event_id("act", entropy.as_ref())?;
    let id2 = counter_a.next_event_id("act", entropy.as_ref())?;
    assert_ne!(id1, id2);

    // 1. WaiverService lifecycle (create, evaluate active/expired, remove, audit redaction).
    let waiver_svc = WaiverService::new(
        Some(Arc::clone(&ws) as Arc<dyn WorkspaceWaiverPort>),
        Some(Arc::clone(&ws) as Arc<dyn WorkspaceFileReadPort>),
        Arc::clone(&entropy),
        audit_trail,
    );
    let created = waiver_svc.create_waiver(CreateWaiverRequest {
        rel_path: None,
        finding_id: "SEC_001".to_string(),
        reason: "Temporary dev waiver with key sk-proj-secret1234567890abcd".to_string(),
        owner: "platform-team".to_string(),
        approved_by: None,
        expires_at_epoch_secs: 2_000,
        source_revision: 1,
        actor: ApprovalActor::CliUser,
        now_epoch_secs: 1_000,
    })?;
    assert!(!created.reason.contains("sk-proj-secret"));
    let active_eval = waiver_svc.evaluate_for_document(None, 1, None, true, 1_500)?;
    assert_eq!(active_eval.active.len(), 1);
    let expired_eval = waiver_svc.evaluate_for_document(None, 1, None, true, 2_500)?;
    assert_eq!(expired_eval.expired.len(), 1);
    assert!(waiver_svc.remove_waiver(RemoveWaiverRequest {
        rel_path: None,
        waiver_id: created.waiver_id,
        actor: ApprovalActor::CliUser,
        now_epoch_secs: 1_600,
    })?);

    // 2. WorkspaceChangeWatchService O(1) debounced transitions.
    let watch =
        WorkspaceChangeWatchService::new(Arc::clone(&ws) as Arc<dyn WorkspaceWatermarkPort>);
    let mut state = WorkspaceWatchPollState::default();
    assert!(matches!(
        watch.step_watch(&mut state, 100, 2)?,
        WorkspaceWatchPollOutcome::Initialized { watermark: (0, 0) }
    ));
    *ws.watermark.lock().map_err(|e| e.to_string())? = (0, 1);
    assert!(matches!(
        watch.step_watch(&mut state, 101, 2)?,
        WorkspaceWatchPollOutcome::Debouncing { watermark: (0, 1) }
    ));
    assert!(matches!(
        watch.step_watch(&mut state, 103, 2)?,
        WorkspaceWatchPollOutcome::Changed { watermark: (0, 1) }
    ));

    // 3. ExportOptionsParser, MultipageBundleExportService, GovernanceReportService, DocumentImportService.
    assert_eq!(
        ExportOptionsParser::parse_theme("minimal-bw")?,
        ThemePreset::MinimalBw
    );
    assert_eq!(
        ExportOptionsParser::parse_theme("default")?,
        ThemePreset::AwsOfficial
    );
    assert_eq!(
        ExportOptionsParser::parse_edge_routing("default")?,
        EdgeRoutingStyle::Orthogonal
    );

    let reg = CatalogRegistry::from_embedded()?;
    let catalog_svc = Arc::new(CatalogService::from_embedded()?);
    let doc: ArchitectureDocument = parse_yaml(SAMPLE_YAML)?;
    let bundle = MultipageBundleExportService::prepare_bundle(
        &reg,
        Some(&Arc::new(LruLayoutCache::new())),
        &doc,
        &p2a_application::NoIconAssets,
        &MultipageBundleRequest {
            bundle_format_label: "svg-zip".to_string(),
            page_format: ExportFormat::Svg,
            file_extension: "svg".to_string(),
            theme: ThemePreset::AwsOfficial,
            edge_routing: EdgeRoutingStyle::Orthogonal,
            png_scale: 1.0,
            strict_aws: true,
            generated_by: "test".to_string(),
        },
        &NeverCancelled,
    )?;
    assert!(!bundle.manifest_pages.is_empty());
    assert!(bundle.files.contains_key("manifest.json"));

    let imported = DocumentImportService::new(Arc::clone(&catalog_svc)).import_yaml_or_json(
        None,
        ImportYamlOrJsonRequest {
            content: SAMPLE_YAML.to_string(),
            format: Some("yaml".to_string()),
            document_id_override: Some("imported_doc".to_string()),
            save: false,
        },
        &ApprovalActor::CliUser,
        1_000,
    )?;
    assert_eq!(imported.document.meta.id, "imported_doc");

    let gov = ArchitectureGovernanceService::new();
    let review =
        gov.review_document_with_budget_policy(p2a_application::ReviewDocumentRequest {
            doc: &doc,
            policy_budget_usd: Some(500.0),
            request_budget_usd: None,
            waivers: Vec::new(),
            now_epoch_secs: 1_500,
            strict_guardrails: false,
            include_not_applicable: false,
        })?;
    let reporter = GovernanceReportService::new();
    let sarif = reporter.build_bundle_sarif(&review, "diagram.p2a.yaml", Some(500.0), false);
    assert_eq!(sarif.version, "2.1.0");
    let pr =
        reporter.render_single_bundle_pr_comment(&review, "diagram.p2a.yaml", Some(500.0), true);
    assert!(pr.len() <= 4096);

    // 4. CatalogAdminService CapabilityDisabled vs configured ArchiveSyncPort.
    let disabled_admin = CatalogAdminService::new(Arc::clone(&catalog_svc), None);
    let err = disabled_admin
        .sync_from_archive_bytes(b"zip")
        .err()
        .ok_or("expected CapabilityDisabled")?;
    assert!(matches!(
        err,
        ApplicationError::Port(pe) if pe.category == PortErrorCategory::CapabilityDisabled
    ));
    let enabled_admin = CatalogAdminService::new(
        catalog_svc,
        Some(Arc::new(StubArchiveSyncPort {
            catalog: reg.clone(),
        })),
    );
    let sync_summary = enabled_admin.sync_from_archive_bytes(b"zip-bytes")?;
    assert!(sync_summary.total_icons > 0);

    // 5. prepare_wire_patch_proposal + build_autofix_proposal_preview.
    let af_preview = review
        .review
        .findings
        .iter()
        .find_map(|f| {
            gov.preview_finding_autofix_with_budget_policy(p2a_application::FindingAutoFixRequest {
                doc: &doc,
                registry: &reg,
                finding_id: &f.finding_id,
                policy_budget_usd: Some(500.0),
                request_budget_usd: None,
                now_epoch_secs: 1_500,
                cancel: &NeverCancelled,
            })
            .ok()
        })
        .ok_or("expected at least one autofixable finding on fixture")?;
    let ai_af = build_autofix_proposal_preview(
        &doc,
        &af_preview,
        "prop_af_1".to_string(),
        "nonce_af".to_string(),
        1_500,
        300,
    )?;
    assert!(ai_af.requires_approval);
    let wire_json = serde_json::to_string(&af_preview.auto_fix.patch)?;
    let wire = prepare_wire_patch_proposal(
        &reg,
        &PrepareWirePatchProposalRequest {
            raw_patch_json: wire_json,
            base_document: doc,
        },
    )?;
    assert!(matches!(wire, WirePatchProposalOutcome::Ready { .. }));

    Ok(())
}

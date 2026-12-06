//! Integration tests for `p2a-infrastructure::AppContainer`, port implementations,
//! and `icon_sync` SHA-256 `content_hash` cache integrity verification (`P0-6`, `P1-3`, `P1-7`).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::{
    CommitHumanApprovedProposalRequest, CreateFromSampleRequest, DecideMcpProposalRequest,
    ImportYamlOrJsonRequest, McpProposalDecision, McpProposalDecisionOutcome, ProbeModelRequest,
    ResolveAiProviderRequest, SaveModelProfileRequest, MCP_PROPOSAL_RUN_KIND,
};
use p2a_catalog::{
    compute_catalog_content_hash, CatalogAssetMode, CatalogRegistry, SyncedCatalogOutput,
    GENERATED_CATALOG_SCHEMA_VERSION,
};
use p2a_infrastructure::{
    load_catalog_from_dir, write_staged_catalog, AppContainer, FsIconAssetResolver,
    OfficialCatalogSyncAdapter,
};
use p2a_ports::{
    ApprovalAction, ApprovalActor, CatalogSyncPort, IconAssetResolverPort, NeverCancelled,
    RuntimeRunRecord,
};
use p2a_schema::catalog::{
    CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
};
use p2a_schema::{canonicalize_document, fingerprint_topology, parse_yaml, CatalogEntryKind};
use p2a_simulation::SimulationConfig;
use p2a_validator::ValidatorOptions;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "p2a_infra_r12b_{label}_{}_{nanos}",
        std::process::id()
    ))
}

fn build_valid_synced_output(
    svg_body: &[u8],
) -> Result<SyncedCatalogOutput, Box<dyn std::error::Error>> {
    let mut assets = BTreeMap::new();
    assets.insert(
        "icons/services/compute/aws-lambda.svg".to_string(),
        svg_body.to_vec(),
    );
    let mut catalog = GeneratedCatalog {
        schema_version: GENERATED_CATALOG_SCHEMA_VERSION,
        source: CatalogSource {
            page_url: "https://aws.amazon.com/architecture/icons/".to_string(),
            archive_url: None,
            archive_sha256: "sha256:test-archive".to_string(),
            release_date: Some("2026-12-01".to_string()),
            retrieved_at: None,
        },
        content_hash: String::new(),
        counts: CatalogCounts {
            categories: 1,
            services: 1,
            resources: 0,
            groups: 0,
        },
        categories: vec![CatalogCategory {
            slug: "compute".to_string(),
            name: "Compute".to_string(),
        }],
        icons: vec![CatalogIconEntry {
            id: "service:compute:aws-lambda".to_string(),
            kind: CatalogEntryKind::Service,
            name: "AWS Lambda".to_string(),
            full_name: None,
            slug: "aws-lambda".to_string(),
            category: Some("compute".to_string()),
            service_entry_id: None,
            aka: Some("Lambda".to_string()),
            asset: "icons/services/compute/aws-lambda.svg".to_string(),
            asset_dark: None,
        }],
    };
    catalog.content_hash = compute_catalog_content_hash(&catalog, &assets)?;
    Ok(SyncedCatalogOutput { catalog, assets })
}

#[tokio::test]
async fn app_container_in_memory_executes_all_application_services_end_to_end() -> TestResult {
    let container = AppContainer::in_memory()?;
    let services = container.services();

    // 1. SampleDocumentService creates, resets, copies, and imports YAML cleanly.
    let ws = services.workspace();
    let created = services.samples.create_from_sample(
        &ws,
        CreateFromSampleRequest {
            sample_id: "ha_three_tier".to_string(),
            document_id: None,
            title: None,
        },
        &ApprovalActor::WebUser,
        1_700_000_000,
    )?;
    assert!(created.is_example);
    assert_eq!(created.document.meta.id, "sample_ha_three_tier");

    let copied = services.samples.save_document_copy(
        &ws,
        &created.document.meta.id,
        &ApprovalActor::WebUser,
        1_700_000_005,
    )?;
    assert!(!copied.is_example);
    assert!(copied.document.meta.id.starts_with("my_ha_three_tier_"));

    let imported = services.samples.import_yaml_or_json(
        Some(&ws),
        ImportYamlOrJsonRequest {
            content: p2a_application::sample_templates::SAMPLE_EVENT_DRIVEN.to_string(),
            format: Some("yaml".to_string()),
            document_id_override: Some("imported_eda".to_string()),
            save: true,
        },
        &ApprovalActor::WebUser,
        1_700_000_010,
    )?;
    assert!(imported.summary.is_some());

    // 2. ValidationService, SimulationService, IacService (including offline pre-flight).
    let val = services
        .validator
        .validate_document(&created.document, ValidatorOptions::default());
    assert!(!val.has_errors());

    let sim = services.simulation.simulate_architecture(
        &created.document,
        &SimulationConfig {
            seed: 7,
            initial_requests: 40,
            max_events: 4_000,
            ..Default::default()
        },
        ValidatorOptions::default(),
        &NeverCancelled,
    )?;
    assert_eq!(sim.provenance.seed, 7);

    let tf_bundle = services.iac.generate_terraform_bundle(
        &imported.document,
        None,
        ValidatorOptions::default(),
    )?;
    assert!(tf_bundle.files.contains_key("main.tf"));
    let hcl_rep = services.iac.validate_hcl_offline(&tf_bundle.files);
    assert!(hcl_rep.valid, "diagnostics: {:?}", hcl_rep.diagnostics);

    let mut bad_hcl = BTreeMap::new();
    bad_hcl.insert(
        "main.tf".to_string(),
        r#"resource "null_resource" "x" { provisioner "local-exec" { command = "id" } }"#
            .to_string(),
    );
    let preflight_err = services
        .iac
        .validate_hcl_with_sandbox(&bad_hcl, None, &NeverCancelled);
    assert!(preflight_err.is_err());

    // 3. ModelProfileService CRUD, SSRF rejection, BYOK status, probe, and provider resolution.
    let ssrf_err = services.models.save_profile(
        SaveModelProfileRequest {
            id: Some("bad_ssrf".to_string()),
            provider_preset: "custom".to_string(),
            protocol: "openai_compatible".to_string(),
            model_id: "gpt-4o".to_string(),
            api_key: Some("sk-test-secret".to_string()),
            clear_api_key: false,
            base_url: Some("http://169.254.169.254/latest/meta-data".to_string()),
        },
        1_700_000_020_000,
    );
    assert!(
        ssrf_err.is_err(),
        "SSRF policy MUST reject AWS IMDS metadata endpoint"
    );

    let (saved_profile, all_profiles) = services.models.save_profile(
        SaveModelProfileRequest {
            id: Some("openrouter_main".to_string()),
            provider_preset: "openrouter".to_string(),
            protocol: "openai_compatible".to_string(),
            model_id: "anthropic/claude-3.7-sonnet".to_string(),
            api_key: Some("sk-or-v1-secret-value".to_string()),
            clear_api_key: false,
            base_url: Some("https://openrouter.ai/api/v1".to_string()),
        },
        1_700_000_021_000,
    )?;
    assert_eq!(all_profiles.len(), 1);
    assert!(saved_profile.has_api_key);
    assert_eq!(
        saved_profile.base_url.as_deref(),
        Some("https://openrouter.ai/api/v1/chat/completions")
    );

    let resolved = services
        .models
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: Some("openrouter_main".to_string()),
            ..Default::default()
        })?;
    assert_eq!(resolved.provider.provider_id(), "openai_compatible");
    assert_eq!(
        resolved.effective_model.as_deref(),
        Some("anthropic/claude-3.7-sonnet")
    );

    let mock_probe = services
        .models
        .probe_provider(
            ProbeModelRequest {
                protocol_or_provider: "mock".to_string(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await?;
    assert!(mock_probe.ok);
    assert_eq!(mock_probe.status, "connected");

    let byok_after = services.models.upsert_byok_key(
        "openai_compatible",
        Some("sk-session-key"),
        Some(Some("https://openrouter.ai/api/v1")),
    )?;
    assert!(byok_after.providers.openai_compatible);
    assert_eq!(
        byok_after.openai_compatible_base_url.as_deref(),
        Some("https://openrouter.ai/api/v1/chat/completions")
    );
    let byok_cleared = services.models.delete_byok_key("openai_compatible")?;
    assert!(byok_cleared.openai_compatible_base_url.is_none());

    let remaining_profiles = services.models.delete_profile("openrouter_main")?;
    assert!(remaining_profiles.is_empty());

    // 4. CatalogService live swap immediately updates snapshot seen by ValidationService & CatalogService.
    let custom_out =
        build_valid_synced_output(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>")?;
    let next_reg = CatalogRegistry::from_parts(
        custom_out.catalog,
        services.catalog.snapshot().rules().clone(),
        CatalogAssetMode::WithAssets,
    )?;
    services.catalog.swap_registry(Arc::new(next_reg));
    assert_eq!(services.catalog.asset_mode(), CatalogAssetMode::WithAssets);
    assert_eq!(services.catalog.snapshot().catalog().icons.len(), 1);
    assert!(services.catalog.get("service:compute:aws-lambda").is_some());

    // Restore embedded catalog for subsequent RuntimeRunService validation test.
    services
        .catalog
        .swap_registry(Arc::new(CatalogRegistry::from_embedded()?));

    // 5. RuntimeRunService enforces human-in-the-loop MCP approval + HMAC + CAS + replay protection.
    let base_doc = created.document.clone();
    let base_fp = fingerprint_topology(&base_doc)?;
    let mut proposed_doc = base_doc.clone();
    proposed_doc.meta.title = "3-Tier HA Web App (Human Approved)".to_string();
    let proposed_doc = canonicalize_document(&proposed_doc);

    let mcp_actor = ApprovalActor::McpAgent {
        client: "test-mcp-client".to_string(),
    };
    let mut unsigned_binding =
        p2a_application::WorkspaceDocumentService::issue_signed_action_token(
            "mcp_prop_1",
            ApprovalAction::CommitAiProposal,
            mcp_actor.clone(),
            &base_doc.meta.id,
            base_doc.document_revision,
            &base_fp,
            1_700_000_050,
            900,
            "initial_nonce_1".to_string(),
            services.approval_verifier.as_ref(),
        )?;
    // Keep signature on initial binding; status is pending_approval so MCP MUST NOT self-commit.
    let pending_run = RuntimeRunRecord {
        run_id: "mcp_prop_1".to_string(),
        document_id: base_doc.meta.id.clone(),
        kind: MCP_PROPOSAL_RUN_KIND.to_string(),
        document_revision: base_doc.document_revision,
        fingerprint: base_fp.clone(),
        engine_version: "prompt2aws-mcp/test".to_string(),
        status: "pending_approval".to_string(),
        artifact: serde_json::json!({
            "document_id": base_doc.meta.id,
            "base_revision": base_doc.document_revision,
            "base_topology_fingerprint": base_fp,
            "proposed_doc": proposed_doc,
            "diff": { "patch_summary": "Rename HA app", "has_destructive_deletes": false, "affected_elements": 1 },
            "approval_binding": unsigned_binding
        }),
        created_at_epoch_secs: 1_700_000_050,
        expires_at_epoch_secs: Some(1_700_000_950),
    };
    services.runtime_runs.save_run(&pending_run)?;

    // Self-approval attempt on `pending_approval` MUST fail!
    let self_approve =
        services
            .runtime_runs
            .commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
                document_id: base_doc.meta.id.clone(),
                proposal_id: "mcp_prop_1".to_string(),
                expected_document_revision: base_doc.document_revision,
                actor: mcp_actor.clone(),
                approval_token_id: Some(unsigned_binding.token_id.clone()),
                now_epoch_secs: 1_700_000_060,
            });
    assert!(
        self_approve.is_err(),
        "MCP agent MUST NOT commit a proposal in pending_approval status"
    );

    // Human reviewer marks proposal approved via Local Web UI.
    let decided = services
        .runtime_runs
        .decide_mcp_proposal(DecideMcpProposalRequest {
            document_id: base_doc.meta.id.clone(),
            proposal_id: "mcp_prop_1".to_string(),
            decision: McpProposalDecision::MarkApproved {
                nonce: "human_approval_nonce_1".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(base_doc.document_revision),
            now_epoch_secs: 1_700_000_070,
        })?;
    let approved_tok_id = match decided {
        McpProposalDecisionOutcome::MarkedApproved {
            approval_token_id, ..
        } => approval_token_id,
        other => return Err(format!("expected MarkedApproved, got {other:?}").into()),
    };

    // Now MCP commit succeeds cleanly, saves document FIRST, and marks run committed.
    let committed = services.runtime_runs.commit_human_approved_proposal(
        CommitHumanApprovedProposalRequest {
            document_id: base_doc.meta.id.clone(),
            proposal_id: "mcp_prop_1".to_string(),
            expected_document_revision: base_doc.document_revision,
            actor: mcp_actor.clone(),
            approval_token_id: Some(approved_tok_id.clone()),
            now_epoch_secs: 1_700_000_080,
        },
    )?;
    assert_eq!(
        committed.document.document_revision,
        base_doc.document_revision + 1
    );
    assert_eq!(
        committed.document.meta.title,
        "3-Tier HA Web App (Human Approved)"
    );

    // Replay commit attempt MUST be rejected!
    let replay =
        services
            .runtime_runs
            .commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
                document_id: base_doc.meta.id.clone(),
                proposal_id: "mcp_prop_1".to_string(),
                expected_document_revision: base_doc.document_revision,
                actor: mcp_actor,
                approval_token_id: Some(approved_tok_id),
                now_epoch_secs: 1_700_000_085,
            });
    assert!(replay.is_err(), "replayed MCP commit MUST be rejected");

    // 6. WorkspaceDocumentService create_version & delete_document.
    let extra_ver = ws.create_version(
        &committed.document,
        Some(&committed.version.version_id),
        &ApprovalActor::WebUser,
        "Manual checkpoint",
        1_700_000_090,
    )?;
    assert_eq!(
        extra_ver.document_revision,
        committed.document.document_revision
    );

    ws.delete_document(
        committed.document.document_revision,
        &committed.document.meta.id,
        &ApprovalActor::WebUser,
        1_700_000_095,
    )?;
    assert!(ws.open_document(&committed.document.meta.id)?.is_none());

    // Keep unused warning clean on binding var
    unsigned_binding.signature = None;
    Ok(())
}

#[test]
fn runtime_run_service_rejects_invalid_proposed_doc_without_burning_proposal() -> TestResult {
    let container = AppContainer::in_memory()?;
    let services = container.services();
    let ws = services.workspace();

    let created = services.samples.create_from_sample(
        &ws,
        CreateFromSampleRequest {
            sample_id: "blank".to_string(),
            document_id: Some("doc_invalid_prop".to_string()),
            title: None,
        },
        &ApprovalActor::WebUser,
        1_700_000_100,
    )?;
    let base_fp = fingerprint_topology(&created.document)?;

    // Invalid AWS document: PrivateSubnet placed at root without VPC parent!
    let bad_doc = parse_yaml(
        r#"schema_version: 1
meta:
  id: "doc_invalid_prop"
  title: "Broken Hierarchy"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "orphan_sub", kind: "private_subnet", label: "Orphan Subnet" }
      nodes: []
      edges: []
"#,
    )?;

    services.runtime_runs.save_run(&RuntimeRunRecord {
        run_id: "mcp_bad_doc".to_string(),
        document_id: "doc_invalid_prop".to_string(),
        kind: MCP_PROPOSAL_RUN_KIND.to_string(),
        document_revision: created.document.document_revision,
        fingerprint: base_fp,
        engine_version: "prompt2aws-mcp/test".to_string(),
        status: "pending_approval".to_string(),
        artifact: serde_json::json!({ "proposed_doc": bad_doc }),
        created_at_epoch_secs: 1_700_000_105,
        expires_at_epoch_secs: Some(1_700_000_900),
    })?;

    let err = services
        .runtime_runs
        .decide_mcp_proposal(DecideMcpProposalRequest {
            document_id: "doc_invalid_prop".to_string(),
            proposal_id: "mcp_bad_doc".to_string(),
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: None,
                fallback_nonce: Some("nonce_bad_doc".to_string()),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(created.document.document_revision),
            now_epoch_secs: 1_700_000_110,
        });
    assert!(
        err.is_err(),
        "re-validation MUST block approving an invalid proposed_doc"
    );

    // Run status must remain pending_approval (NOT burned to committed).
    let persisted = services
        .runtime_runs
        .get_run("mcp_bad_doc")?
        .ok_or("run missing")?;
    assert_eq!(persisted.status, "pending_approval");
    Ok(())
}

#[test]
fn icon_sync_verifies_sha256_content_hash_and_rejects_tampered_or_missing_cached_svg() -> TestResult
{
    let root = unique_temp_dir("icon_checksum");
    let cache_dir = root.join("icons_cache");

    let valid =
        build_valid_synced_output(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>")?;
    let unchanged = write_staged_catalog(&cache_dir, &valid)?;
    assert!(!unchanged);

    // Second staged write with identical hash is a clean no-op.
    assert!(write_staged_catalog(&cache_dir, &valid)?);

    // Verified load succeeds in WithAssets mode.
    let loaded = load_catalog_from_dir(&cache_dir)?;
    assert_eq!(loaded.asset_mode(), CatalogAssetMode::WithAssets);
    assert_eq!(loaded.catalog().content_hash, valid.catalog.content_hash);

    // OfficialCatalogSyncAdapter::load_cached_catalog succeeds and FsIconAssetResolver reads SVG safely.
    let shared_root = Arc::new(RwLock::new(Some(cache_dir.clone())));
    let sync_adapter =
        OfficialCatalogSyncAdapter::new(Some(cache_dir.clone()), Arc::clone(&shared_root));
    let cached = sync_adapter
        .load_cached_catalog()?
        .ok_or("expected cached catalog")?;
    assert_eq!(cached.asset_mode, "with-assets");
    assert_eq!(cached.svg_assets_count, 1);

    let resolver = FsIconAssetResolver::from_shared_root(shared_root);
    let svg_bytes = resolver
        .resolve_svg_bytes("icons/services/compute/aws-lambda.svg")?
        .ok_or("expected SVG bytes")?;
    assert!(svg_bytes.starts_with(b"<svg"));
    assert!(
        resolver.resolve_svg_bytes("../etc/passwd").is_err(),
        "path traversal MUST be rejected by FsIconAssetResolver"
    );

    // 1. Tamper SVG bytes on disk -> SHA-256 content_hash verification MUST FAIL!
    let svg_path = cache_dir
        .join("icons")
        .join("services")
        .join("compute")
        .join("aws-lambda.svg");
    fs::write(&svg_path, b"<svg><script>alert(1)</script></svg>")?;
    let tampered_err = match load_catalog_from_dir(&cache_dir) {
        Ok(_) => return Err("expected load_catalog_from_dir to reject tampered SVG bytes".into()),
        Err(err) => err.to_string(),
    };
    assert!(
        tampered_err.contains("content_hash mismatch"),
        "expected content_hash mismatch error, got: {tampered_err}"
    );
    assert!(sync_adapter.load_cached_catalog().is_err());

    // 2. Delete SVG file while `icons/` exists -> corrupted cache MUST FAIL!
    fs::remove_file(&svg_path)?;
    let missing_err = match load_catalog_from_dir(&cache_dir) {
        Ok(_) => {
            return Err("expected load_catalog_from_dir to reject missing SVG in cache".into())
        }
        Err(err) => err.to_string(),
    };
    assert!(
        missing_err.contains("corrupted icon cache"),
        "expected corrupted icon cache error, got: {missing_err}"
    );

    // 3. Staged write with forged catalog content_hash MUST FAIL before promoting!
    let mut forged = build_valid_synced_output(b"<svg>clean</svg>")?;
    forged.catalog.content_hash = "sha256:00000000000000000000000000000000".to_string();
    assert!(write_staged_catalog(&root.join("forged_cache"), &forged).is_err());

    // 4. AppContainer exposes workspace write lock & staged directory atomic commit (`P1-5`).
    let container = AppContainer::in_memory_with_workspace(&root)?;
    let lease = container.acquire_write_lock("r13c-test", 1_700_000_000, 60)?;
    assert_eq!(lease.lease().owner, "r13c-test");
    assert!(container
        .acquire_write_lock("r13c-contender", 1_700_000_010, 60)
        .is_err());
    drop(lease);
    let _reacquired = container.acquire_write_lock("r13c-after-drop", 1_700_000_020, 60)?;

    let mut tf_files = BTreeMap::new();
    tf_files.insert("main.tf".to_string(), b"# terraform\n".to_vec());
    tf_files.insert("variables.tf".to_string(), b"# vars\n".to_vec());
    container.write_directory_staged(std::path::Path::new("tf_out"), &tf_files)?;
    assert!(root.join("tf_out").join("main.tf").is_file());
    assert!(root.join("tf_out").join("variables.tf").is_file());

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

//! Integration tests for `prompt2aws-desktop` in-process IPC bridge & workspace confinement.

use p2a_application::{
    AddElementRequest, AddElementType, AutoLayoutRequest, DriftSyncDirection, ExportFormat,
    MoveNodeParentRequest,
};
use p2a_infrastructure::AppContainer;
use p2a_schema::patch::CURRENT_PATCH_VERSION;
use p2a_schema::{
    fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument, LayoutPatch,
    PatchActor, PatchSource, TopologyOperation, TopologyPatch,
};
use prompt2aws_desktop::{
    DesktopAiProposeRequest, DesktopDriftSyncApplyRequest, DesktopIpcBridge,
    DesktopSaveSessionModelRequest,
};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SAMPLE_DRAWIO: &str = r#"<mxfile host="app.diagrams.net"><diagram id="p1" name="Page-1"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="n1" value="API" style="rounded=1;" vertex="1" parent="1"><mxGeometry x="40" y="40" width="120" height="60" as="geometry"/></mxCell></root></mxGraphModel></diagram></mxfile>"#;

fn temp_test_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_desktop_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn desktop_ipc_runs_offline_in_process_and_blocks_path_traversal() {
    fn assert_tauri_state_compatible<T: Send + Sync + 'static>() {}
    assert_tauri_state_compatible::<DesktopIpcBridge>();

    let dir = temp_test_dir("offline_base");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bridge = DesktopIpcBridge::from_container(&container);
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert!(bridge.cmd_health().ok);
    let saved = bridge.cmd_save_document(None, &doc, "Desktop open");
    assert!(saved.ok);
    let ver0_id = saved
        .data
        .as_ref()
        .and_then(|d| d["version"]["version_id"].as_str())
        .unwrap_or_default()
        .to_string();
    assert!(!ver0_id.is_empty());

    assert!(bridge.cmd_list_documents().ok);
    let fetched = bridge.cmd_get_document(&doc.meta.id);
    assert!(fetched.ok);
    assert_eq!(
        fetched
            .data
            .as_ref()
            .and_then(|d| d["document"]["meta"]["id"].as_str()),
        Some(doc.meta.id.as_str())
    );

    let mut doc_v1 = doc.clone();
    doc_v1.document_revision = 1;
    doc_v1.meta.title = "Updated Desktop Title".to_string();
    assert!(
        bridge
            .cmd_save_document(Some(0), &doc_v1, "Desktop rename")
            .ok
    );

    let unapproved_restore = bridge.cmd_restore_version(&doc.meta.id, &ver0_id, 1, false);
    assert!(!unapproved_restore.ok);
    assert_eq!(
        unapproved_restore.error_code.as_deref(),
        Some("APP_APPROVAL_REQUIRED")
    );

    let ok_restore = bridge.cmd_restore_version(&doc.meta.id, &ver0_id, 1, true);
    assert!(ok_restore.ok);
    assert_eq!(
        ok_restore
            .data
            .as_ref()
            .and_then(|d| d["target_version_revision"].as_u64()),
        Some(0)
    );

    let versions = bridge.cmd_list_versions(&doc.meta.id);
    assert!(versions.ok);
    assert!(versions
        .data
        .as_ref()
        .and_then(|d| d["versions"].as_array())
        .is_some_and(|v| v.len() >= 3));

    assert!(bridge.cmd_layout_document(&doc.meta.id, None).ok);
    assert!(bridge.cmd_generate_terraform(&doc.meta.id).ok);
    let sim = bridge.cmd_simulate(&doc.meta.id, 42);
    assert!(sim.ok);
    assert!(sim
        .data
        .as_ref()
        .and_then(|d| d["provenance"]["catalog_content_hash"].as_str())
        .is_some());
    assert!(bridge.cmd_workbench_snapshot(&doc.meta.id, 42).ok);

    let bad_export = bridge.cmd_export_to_workspace(&doc.meta.id, ExportFormat::Svg, "../evil.svg");
    assert!(!bad_export.ok);
    assert_eq!(
        bad_export.error_code.as_deref(),
        Some("DESKTOP_PATH_TRAVERSAL")
    );

    let ok_export =
        bridge.cmd_export_to_workspace(&doc.meta.id, ExportFormat::Svg, "out/desktop.svg");
    assert!(ok_export.ok);

    let svg_art =
        bridge.cmd_export_artifact(&doc.meta.id, ExportFormat::Svg, None, None, None, false);
    assert!(svg_art.ok);
    assert_eq!(
        svg_art
            .data
            .as_ref()
            .and_then(|d| d["content"]["encoding"].as_str()),
        Some("utf-8")
    );
    let png_art = bridge.cmd_export_artifact(
        &doc.meta.id,
        ExportFormat::Png,
        None,
        None,
        Some(1.0),
        false,
    );
    assert!(png_art.ok);
    assert_eq!(
        png_art
            .data
            .as_ref()
            .and_then(|d| d["content"]["encoding"].as_str()),
        Some("base64")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn desktop_ipc_samples_import_canvas_and_catalog_roundtrips() {
    let dir = temp_test_dir("samples_catalog");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bridge = DesktopIpcBridge::from_container(&container);

    let sample = bridge.cmd_create_from_sample("ha_three_tier", None, None);
    assert!(sample.ok, "sample failed: {:?}", sample.error_message);
    let doc_id = sample
        .data
        .as_ref()
        .and_then(|d| d["summary"]["id"].as_str())
        .unwrap_or_default()
        .to_string();
    assert!(!doc_id.is_empty());

    let copy = bridge.cmd_save_copy(&doc_id, None);
    assert!(copy.ok);
    assert!(bridge.cmd_reset_sample(&doc_id).ok);

    let fetched = bridge.cmd_get_document(&doc_id);
    assert!(fetched.ok);
    let rev = fetched
        .data
        .as_ref()
        .and_then(|d| d["document"]["document_revision"].as_u64())
        .unwrap_or(0);
    let page_id = fetched
        .data
        .as_ref()
        .and_then(|d| d["document"]["pages"][0]["id"].as_str())
        .unwrap_or("page_main")
        .to_string();

    let added = bridge.cmd_add_element_atomic(
        &doc_id,
        &AddElementRequest {
            expected_document_revision: rev,
            page_id: Some(page_id.clone()),
            element_type: AddElementType::Node,
            catalog_entry_id: Some("service:storage:amazon-simple-storage-service".to_string()),
            slug: Some("amazon-simple-storage-service".to_string()),
            container_kind: None,
            label: Some("Orders Bucket".to_string()),
            subtitle: None,
            preferred_parent_id: None,
            quick_connect_from: None,
            pin_position: None,
            request_id: Some("req_add_sqs".to_string()),
        },
    );
    assert!(added.ok, "add_element failed: {:?}", added.error_message);
    let added_rev = added
        .data
        .as_ref()
        .and_then(|d| d["summary"]["document_revision"].as_u64())
        .unwrap_or(0);
    let added_id = added
        .data
        .as_ref()
        .and_then(|d| d["added_id"].as_str())
        .unwrap_or_default()
        .to_string();

    let auto = bridge.cmd_auto_layout_atomic(
        &doc_id,
        &AutoLayoutRequest {
            expected_document_revision: added_rev,
            page_id: Some(page_id.clone()),
            adopt_visual_containment: true,
            request_id: Some("req_auto".to_string()),
        },
    );
    assert!(auto.ok, "auto_layout failed: {:?}", auto.error_message);

    let after_auto_doc = bridge.cmd_get_document(&doc_id);
    let parsed_doc: ArchitectureDocument = serde_json::from_value(
        after_auto_doc
            .data
            .as_ref()
            .map(|d| d["document"].clone())
            .unwrap_or_default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let topo_fp = fingerprint_topology(&parsed_doc).unwrap_or_default();

    let patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: CURRENT_PATCH_VERSION,
        document_revision: Some(parsed_doc.document_revision),
        target_page_id: page_id,
        base_topology_fingerprint: topo_fp,
        base_full_fingerprint: None,
        summary: "Remove added SQS node".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req_del_node".to_string(),
        },
        operations: vec![TopologyOperation::DeleteNode {
            id: added_id,
            cascade: false,
        }],
    };
    let patched =
        bridge.cmd_apply_topology_patch(&doc_id, parsed_doc.document_revision, &patch, false);
    assert!(
        patched.ok,
        "topology patch failed: {:?}",
        patched.error_message
    );

    // Layout patch keeps topology_fingerprint invariant.
    let after_patch_doc = bridge.cmd_get_document(&doc_id);
    let p_doc: ArchitectureDocument = serde_json::from_value(
        after_patch_doc
            .data
            .as_ref()
            .map(|d| d["document"].clone())
            .unwrap_or_default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let lp = LayoutPatch {
        patch_kind: "layout".to_string(),
        patch_version: CURRENT_PATCH_VERSION,
        document_revision: Some(p_doc.document_revision),
        target_page_id: p_doc.pages[0].id.clone(),
        base_full_fingerprint: fingerprint_full(&p_doc).unwrap_or_default(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req_lp".to_string(),
        },
        operations: vec![],
    };
    assert!(
        bridge
            .cmd_apply_layout_patch(&doc_id, p_doc.document_revision, &lp)
            .ok
    );

    // YAML & Draw.io import
    let yaml_imp = bridge.cmd_import_yaml(
        GOLDEN_AWS,
        Some("yaml".to_string()),
        Some("imported_yaml_doc".to_string()),
        true,
    );
    assert!(
        yaml_imp.ok,
        "import_yaml failed: {:?}",
        yaml_imp.error_message
    );
    assert!(
        bridge
            .cmd_import_drawio(SAMPLE_DRAWIO, Some("drawio_preview".to_string()), None)
            .ok
    );

    // Catalog search, metadata, icon lookup & traversal protection
    let cat_search = bridge.cmd_search_catalog("lambda", Some(5));
    assert!(cat_search.ok);
    assert!(cat_search
        .data
        .as_ref()
        .and_then(|d| d["results"].as_array())
        .is_some_and(|r| !r.is_empty()));
    assert!(bridge.cmd_get_catalog_metadata().ok);

    let bad_icon = bridge.cmd_get_catalog_icon("../escape.svg");
    assert!(!bad_icon.ok);
    assert_eq!(
        bad_icon.error_code.as_deref(),
        Some("SECURITY_PATH_TRAVERSAL")
    );
    let missing_icon = bridge.cmd_get_catalog_icon("compute/nonexistent.svg");
    assert!(!missing_icon.ok);
    assert_eq!(missing_icon.error_code.as_deref(), Some("ICON_NOT_FOUND"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn desktop_ipc_governance_autofix_iac_drift_pricing_and_models() {
    let dir = temp_test_dir("gov_iac");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bridge = DesktopIpcBridge::from_container(&container);

    let sample = bridge.cmd_create_from_sample("aws_workload_discovery", None, None);
    assert!(sample.ok);
    let doc_id = sample
        .data
        .as_ref()
        .and_then(|d| d["summary"]["id"].as_str())
        .unwrap_or_default()
        .to_string();

    // Pricing & multi-format IaC starter
    let pricing = bridge.cmd_estimate_pricing(&doc_id);
    assert!(pricing.ok);
    assert!(pricing
        .data
        .as_ref()
        .and_then(|d| d["pricing"]["total_monthly_usd_est"].as_f64())
        .is_some());
    assert!(
        bridge
            .cmd_generate_iac(&doc_id, Some("cloudformation"), None)
            .ok
    );
    assert!(bridge.cmd_generate_iac(&doc_id, Some("cdk"), None).ok);

    // IaC static validation (default + invalid HCL)
    let iac_ok = bridge.cmd_validate_iac(&doc_id, None, None);
    assert!(iac_ok.ok);
    let mut bad_files = std::collections::BTreeMap::new();
    bad_files.insert(
        "main.tf".to_string(),
        "resource \"aws_s3_bucket\" \"b\" { acl = \"public-read\" }".to_string(),
    );
    let iac_bad = bridge.cmd_validate_iac(&doc_id, Some(bad_files), None);
    assert!(iac_bad.ok);

    // Drift compare
    let tf_hcl = "resource \"aws_s3_bucket\" \"uploads\" { bucket = \"my-uploads\" }\n";
    let drift = bridge.cmd_compare_drift(&doc_id, "terraform", Some("main.tf"), tf_hcl, None);
    assert!(drift.ok, "drift failed: {:?}", drift.error_message);
    assert_eq!(
        drift
            .data
            .as_ref()
            .and_then(|d| d["requires_approval"].as_bool()),
        Some(true)
    );

    // Well-Architected Review -> AutoFix Preview -> Commit (with replay rejection)
    let review = bridge.cmd_review_document(&doc_id, Some(500.0), false, false);
    assert!(review.ok);
    let findings = review
        .data
        .as_ref()
        .and_then(|d| d["bundle"]["review"]["findings"].as_array())
        .cloned()
        .unwrap_or_default();
    let fixable_id = findings
        .iter()
        .find(|f| f["autofix_available"].as_bool() == Some(true))
        .and_then(|f| f["finding_id"].as_str())
        .map(str::to_string)
        .unwrap_or_default();
    assert!(
        !fixable_id.is_empty(),
        "expected at least one autofixable finding"
    );

    let af = bridge.cmd_preview_autofix(&doc_id, &fixable_id, Some(500.0), None);
    assert!(af.ok, "autofix preview failed: {:?}", af.error_message);
    let af_json = af.data.as_ref().unwrap_or(&serde_json::Value::Null);
    assert_eq!(af_json["requires_approval"].as_bool(), Some(true));
    assert_eq!(af_json["committed"].as_bool(), Some(false));
    // Raw HMAC token signature must NEVER leak to WebView.
    assert!(af_json.get("approval_token").is_none());

    let pid = af_json["proposal_id"].as_str().unwrap_or_default();
    let rev = af_json["provenance"]["base_document_revision"]
        .as_u64()
        .unwrap_or(0);
    let fp = af_json["provenance"]["base_topology_fingerprint"]
        .as_str()
        .unwrap_or_default();

    let unapproved = bridge.cmd_ai_commit(&doc_id, pid, rev, fp, false);
    assert!(!unapproved.ok);
    assert_eq!(
        unapproved.error_code.as_deref(),
        Some("APP_APPROVAL_REQUIRED")
    );

    let committed = bridge.cmd_ai_commit(&doc_id, pid, rev, fp, true);
    assert!(
        committed.ok,
        "autofix commit failed: {:?}",
        committed.error_message
    );

    let replay = bridge.cmd_ai_commit(&doc_id, pid, rev, fp, true);
    assert!(!replay.ok);
    assert_eq!(
        replay.error_code.as_deref(),
        Some("PROPOSAL_ALREADY_COMMITTED")
    );

    // Session models (API key never serialized)
    let saved_model = bridge.cmd_save_session_model(DesktopSaveSessionModelRequest {
        id: Some("custom_openai".to_string()),
        provider_preset: "openai".to_string(),
        protocol: "openai".to_string(),
        model_id: "gpt-4o-mini".to_string(),
        api_key: Some("sk-proj-testsecret1234567890".to_string()),
        clear_api_key: None,
        base_url: None,
    });
    assert!(saved_model.ok);
    let dumped = serde_json::to_string(&saved_model).unwrap_or_default();
    assert!(!dumped.contains("sk-proj-testsecret1234567890"));
    assert_eq!(
        saved_model
            .data
            .as_ref()
            .and_then(|d| d["model"]["has_api_key"].as_bool()),
        Some(true)
    );
    assert!(bridge.cmd_list_session_models().ok);
    assert!(bridge.cmd_delete_session_model("custom_openai").ok);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn desktop_ipc_ai_propose_commit_and_redacted_chat_history() {
    let dir = temp_test_dir("ai_chat");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bridge = DesktopIpcBridge::from_container(&container);

    // 1. Generate new document preview (defers chat until commit).
    let gen_resp = bridge
        .cmd_ai_propose(DesktopAiProposeRequest {
            document_id: Some("desktop_gen_doc".to_string()),
            document_title: Some("Desktop AI Gen".to_string()),
            is_generate: Some(true),
            prompt: "Create serverless API with sk-proj-secretkeyvalue123456789012".to_string(),
            provider: Some("mock".to_string()),
            ..Default::default()
        })
        .await;
    assert!(
        gen_resp.ok,
        "ai_propose generate failed: {:?}",
        gen_resp.error_message
    );
    let gen_data = gen_resp.data.as_ref().unwrap_or(&serde_json::Value::Null);
    let gen_pid = gen_data["proposal_id"].as_str().unwrap_or_default();
    let gen_rev = gen_data["provenance"]["base_document_revision"]
        .as_u64()
        .unwrap_or(0);
    let gen_fp = gen_data["provenance"]["base_topology_fingerprint"]
        .as_str()
        .unwrap_or_default();

    let gen_commit = bridge.cmd_ai_commit("desktop_gen_doc", gen_pid, gen_rev, gen_fp, true);
    assert!(
        gen_commit.ok,
        "ai_commit generate failed: {:?}",
        gen_commit.error_message
    );

    // Chat history should exist and have secret redacted.
    let chat1 = bridge.cmd_list_chat_messages("desktop_gen_doc", None);
    assert!(chat1.ok);
    let chat1_json = serde_json::to_string(&chat1).unwrap_or_default();
    assert!(!chat1_json.contains("sk-proj-secretkeyvalue123456789012"));
    assert!(chat1
        .data
        .as_ref()
        .and_then(|d| d["messages"].as_array())
        .is_some_and(|m| m.len() == 2));

    // 2. Patch existing document via cmd_ai_propose -> cmd_ai_commit.
    let patch_resp = bridge
        .cmd_ai_propose(DesktopAiProposeRequest {
            document_id: Some("desktop_gen_doc".to_string()),
            is_generate: Some(false),
            prompt: "Add SQS queue".to_string(),
            provider: Some("mock".to_string()),
            ..Default::default()
        })
        .await;
    assert!(
        patch_resp.ok,
        "ai_propose patch failed: {:?}",
        patch_resp.error_message
    );
    let p_data = patch_resp.data.as_ref().unwrap_or(&serde_json::Value::Null);
    let p_pid = p_data["proposal_id"].as_str().unwrap_or_default();
    let p_rev = p_data["provenance"]["base_document_revision"]
        .as_u64()
        .unwrap_or(0);
    let p_fp = p_data["provenance"]["base_topology_fingerprint"]
        .as_str()
        .unwrap_or_default();

    // Wrong revision triggers EditGateConflict without burning proposal.
    let stale = bridge.cmd_ai_commit("desktop_gen_doc", p_pid, p_rev + 99, p_fp, true);
    assert!(!stale.ok);
    assert_eq!(stale.error_code.as_deref(), Some("APP_EDIT_GATE_CONFLICT"));

    let p_commit = bridge.cmd_ai_commit("desktop_gen_doc", p_pid, p_rev, p_fp, true);
    assert!(
        p_commit.ok,
        "ai_commit patch failed: {:?}",
        p_commit.error_message
    );

    let cleared = bridge.cmd_clear_chat_messages("desktop_gen_doc");
    assert!(cleared.ok);
    assert!(
        cleared
            .data
            .as_ref()
            .and_then(|d| d["cleared"].as_u64())
            .unwrap_or(0)
            >= 4
    );

    let after_clear = bridge.cmd_list_chat_messages("desktop_gen_doc", None);
    assert!(after_clear
        .data
        .as_ref()
        .and_then(|d| d["messages"].as_array())
        .is_some_and(|m| m.is_empty()));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn desktop_v6_workspace_inbox_cas_and_repeated_review_runs(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_test_dir("v6_workspace_inbox");
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);

    let sample =
        bridge.cmd_create_from_sample("ha_three_tier", None, Some("V6 Desktop Doc".to_string()));
    assert!(sample.ok);
    let doc: ArchitectureDocument = serde_json::from_value(
        sample
            .data
            .as_ref()
            .map(|d| d["document"].clone())
            .unwrap_or_default(),
    )?;

    // Repeated same-second cmd_review_document calls must not collide on waf_* run_id.
    assert!(
        bridge
            .cmd_review_document(&doc.meta.id, None, false, false)
            .ok
    );
    assert!(
        bridge
            .cmd_review_document(&doc.meta.id, None, false, false)
            .ok
    );

    // Create a pre-doc proposal + delete request proposal via RuntimeRunService.
    let mut pre_doc = doc.clone();
    pre_doc.meta.id = "desktop_pre_doc".to_string();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_800_000_000);
    container
        .services()
        .runtime_runs
        .create_typed_mcp_proposal(p2a_application::CreateTypedMcpProposalRequest {
            proposal_id: "desk_pre_1".to_string(),
            document_id: "desktop_pre_doc".to_string(),
            subtype: p2a_application::ProposalSubtype::GeneratePreview,
            is_pre_document_draft: true,
            base_document_revision: 0,
            base_topology_fingerprint: String::new(),
            proposer_actor: p2a_ports::ApprovalActor::McpAgent {
                client: "cursor".to_string(),
            },
            proposed_document: pre_doc,
            diff: serde_json::json!({"summary": "Desktop pre-doc"}),
            approval_binding: None,
            engine_version: "mcp/1".to_string(),
            created_at_epoch_secs: now,
            ttl_secs: 600,
        })?;

    container
        .services()
        .runtime_runs
        .create_delete_request_proposal(p2a_application::CreateDeleteRequestProposal {
            proposal_id: "desk_del_1".to_string(),
            document_id: doc.meta.id.clone(),
            expected_revision: doc.document_revision,
            proposer_actor: p2a_ports::ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            approval_binding: None,
            created_at_epoch_secs: now,
            ttl_secs: 600,
        })?;

    let ws_list = bridge.p2a_list_workspace_mcp_proposals(None);
    assert!(
        ws_list.ok,
        "list workspace proposals failed: {:?}",
        ws_list.error_message
    );
    let items = ws_list
        .data
        .as_ref()
        .and_then(|d| d["proposals"].as_array())
        .ok_or("missing proposals array")?;
    assert_eq!(items.len(), 2);

    let del_prev = bridge.p2a_preview_workspace_mcp_proposal("desk_del_1");
    assert!(del_prev.ok);
    assert_eq!(
        del_prev
            .data
            .as_ref()
            .and_then(|d| d["preview_kind"].as_str()),
        Some("delete_impact")
    );

    // Single-step approve without token/binding is blocked by no-self-approval guard.
    let no_self = bridge.p2a_decide_workspace_mcp_proposal(
        "desk_del_1",
        "approve",
        Some(doc.document_revision),
        Some(0),
        None,
    );
    assert!(!no_self.ok);
    assert_eq!(no_self.error_code.as_deref(), Some("APP_APPROVAL_REQUIRED"));

    // Two-step mark_approved (state_revision 0 -> 1), then stale CAS rejected, then state_revision 1 succeeds.
    let mark = bridge.p2a_decide_workspace_mcp_proposal(
        "desk_del_1",
        "mark_approved",
        Some(doc.document_revision),
        Some(0),
        None,
    );
    assert!(mark.ok, "mark_approved failed: {:?}", mark.error_message);

    let stale_dec = bridge.p2a_decide_workspace_mcp_proposal(
        "desk_del_1",
        "approve",
        Some(doc.document_revision),
        Some(0),
        None,
    );
    assert!(!stale_dec.ok);

    let ok_dec = bridge.p2a_decide_workspace_mcp_proposal(
        "desk_del_1",
        "approve",
        Some(doc.document_revision),
        Some(1),
        None,
    );
    assert!(ok_dec.ok, "decide failed: {:?}", ok_dec.error_message);
    assert_eq!(
        ok_dec.data.as_ref().and_then(|d| d["deleted"].as_bool()),
        Some(true)
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn desktop_cmd_save_document_enforces_limits_validation_cas_and_destructive_approval(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_test_dir("save_r17_a1");
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);
    let mut base = parse_yaml(GOLDEN_AWS)?;
    base.meta.id = "desk_r17_save".to_string();

    // 1. >32 pages rejected
    let mut too_many = base.clone();
    for i in 2..=33usize {
        let mut p = too_many.pages[0].clone();
        p.id = format!("page_{i}");
        p.name = format!("Page {i}");
        too_many.pages.push(p);
    }
    let lim_resp = bridge.cmd_save_document(None, &too_many, "too many pages");
    assert!(!lim_resp.ok);

    // 2. Invalid AWS scope rejected with APP_VALIDATION_BLOCKED
    let mut invalid = base.clone();
    invalid.pages[0].topology.containers[0].kind = p2a_schema::ContainerKind::PrivateSubnet;
    let val_resp = bridge.cmd_save_document(None, &invalid, "invalid scope");
    assert!(!val_resp.ok);
    assert_eq!(
        val_resp.error_code.as_deref(),
        Some("APP_VALIDATION_BLOCKED")
    );

    // 3. Seed valid rev 0, then destructive save without approval -> APP_APPROVAL_REQUIRED
    let seed_resp = bridge.cmd_save_document(None, &base, "seed");
    assert!(seed_resp.ok, "seed failed: {:?}", seed_resp.error_message);
    let mut destructive = base.clone();
    destructive.document_revision = 1;
    let drop_id = destructive.pages[0].topology.nodes[0].id.clone();
    destructive.pages[0]
        .topology
        .nodes
        .retain(|n| n.id != drop_id);
    destructive.pages[0]
        .topology
        .edges
        .retain(|e| e.from != drop_id && e.to != drop_id);

    let unapproved = bridge.cmd_save_document(Some(0), &destructive, "unapproved destructive");
    assert!(!unapproved.ok);
    assert_eq!(
        unapproved.error_code.as_deref(),
        Some("APP_APPROVAL_REQUIRED")
    );

    // 4. Preview + commit_replace_document with minted token succeeds, and approve_destructive succeeds
    let preview_resp = bridge.cmd_preview_replace_document(Some(0), &destructive, true);
    assert!(
        preview_resp.ok,
        "preview_replace failed: {:?}",
        preview_resp.error_message
    );
    let preview_tok: prompt2aws_desktop::ApprovalToken = serde_json::from_value(
        preview_resp
            .data
            .as_ref()
            .map(|d| d["preview"]["approval_token"].clone())
            .unwrap_or_default(),
    )?;
    let committed = bridge.cmd_commit_replace_document(
        "desk_r17_save",
        Some(0),
        &destructive,
        "approved via token",
        false,
        Some(&preview_tok),
    );
    assert!(
        committed.ok,
        "commit_replace failed: {:?}",
        committed.error_message
    );
    assert_eq!(
        committed
            .data
            .as_ref()
            .and_then(|d| d["document"]["document_revision"].as_u64()),
        Some(1)
    );

    let mut destructive2 = destructive.clone();
    destructive2.document_revision = 2;
    let drop2 = destructive2.pages[0].topology.nodes[0].id.clone();
    destructive2.pages[0]
        .topology
        .nodes
        .retain(|n| n.id != drop2);
    destructive2.pages[0]
        .topology
        .edges
        .retain(|e| e.from != drop2 && e.to != drop2);
    let approved =
        bridge.cmd_save_document_with_approval(Some(1), &destructive2, "approved", true, None);
    assert!(
        approved.ok,
        "approved save failed: {:?}",
        approved.error_message
    );
    assert_eq!(
        approved
            .data
            .as_ref()
            .and_then(|d| d["document"]["document_revision"].as_u64()),
        Some(2)
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn desktop_session_models_clear_api_key_storage_mode_and_byok_session_parity(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_test_dir("models_byok_r17_a2");
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);

    // 1. Save model profile -> reports storage_mode == "memory" & has_api_key == true
    let saved = bridge.cmd_save_session_model(DesktopSaveSessionModelRequest {
        id: Some("desk_prof_1".to_string()),
        provider_preset: "OpenAI".to_string(),
        protocol: "openai".to_string(),
        model_id: "gpt-4o-mini".to_string(),
        api_key: Some("sk-desktop-secret-123".to_string()),
        clear_api_key: None,
        base_url: None,
    });
    assert!(saved.ok, "save failed: {:?}", saved.error_message);
    let saved_data = saved.data.as_ref().ok_or("missing data")?;
    assert_eq!(saved_data["model"]["has_api_key"], true);
    assert_eq!(saved_data["model"]["storage_mode"], "memory");

    // 2. clear_api_key: Some(true) wipes key while preserving profile metadata
    let cleared = bridge.cmd_save_session_model(DesktopSaveSessionModelRequest {
        id: Some("desk_prof_1".to_string()),
        provider_preset: "OpenAI".to_string(),
        protocol: "openai".to_string(),
        model_id: "gpt-4o-mini".to_string(),
        api_key: None,
        clear_api_key: Some(true),
        base_url: None,
    });
    assert!(cleared.ok, "clear failed: {:?}", cleared.error_message);
    let clr_data = cleared.data.as_ref().ok_or("missing data")?;
    assert_eq!(clr_data["model"]["has_api_key"], false);
    assert_eq!(clr_data["model"]["storage_mode"], "memory");

    // 3. Delete profile removes it from list
    let deleted = bridge.cmd_delete_session_model("desk_prof_1");
    assert!(deleted.ok);
    assert_eq!(
        deleted
            .data
            .as_ref()
            .and_then(|d| d["models"].as_array())
            .map(Vec::len),
        Some(0)
    );

    // 4. Desktop session BYOK set / status / delete operate strictly in RAM
    let set_byok = bridge.cmd_set_byok_session(
        "openai_compatible",
        Some("sk-desk-byok-ram"),
        Some(Some("https://openrouter.ai/api/v1")),
    );
    assert!(set_byok.ok, "set_byok failed: {:?}", set_byok.error_message);
    let set_byok_data = set_byok.data.as_ref().ok_or("missing byok data")?;
    assert_eq!(set_byok_data["providers"]["openai_compatible"], true);
    assert_eq!(set_byok_data["storage_mode"], "memory");
    assert_eq!(set_byok_data["sources"]["openai_compatible"], "memory");

    let get_byok = bridge.cmd_get_byok_status();
    assert!(get_byok.ok);
    assert_eq!(
        get_byok
            .data
            .as_ref()
            .and_then(|d| d["providers"]["openai_compatible"].as_bool()),
        Some(true)
    );

    let del_byok = bridge.cmd_delete_byok_session("openai_compatible");
    assert!(del_byok.ok);
    let del_byok_data = del_byok.data.as_ref().ok_or("missing del data")?;
    assert_eq!(del_byok_data["deleted_provider"], "openai_compatible");
    assert_eq!(del_byok_data["providers"]["openai_compatible"], false);
    assert_eq!(del_byok_data["sources"]["openai_compatible"], "none");
    assert!(del_byok_data["openai_compatible_base_url"].is_null());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn desktop_ipc_undo_redo_and_history_cursor_parity() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_test_dir("undo_redo");
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);
    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "doc_desk_undo".to_string();
    doc.meta.title = "Step 1".to_string();
    assert!(bridge.cmd_save_document(None, &doc, "v1").ok);

    doc.document_revision = 1;
    doc.meta.title = "Step 2".to_string();
    assert!(bridge.cmd_save_document(Some(0), &doc, "v2").ok);

    doc.document_revision = 2;
    doc.meta.title = "Step 3".to_string();
    assert!(bridge.cmd_save_document(Some(1), &doc, "v3").ok);

    let list = bridge.cmd_list_versions("doc_desk_undo");
    assert!(list.ok);
    let list_data = list.data.as_ref().ok_or("missing list data")?;
    assert_eq!(list_data["history_cursor"]["can_undo"], true);
    assert_eq!(list_data["history_cursor"]["can_redo"], false);
    assert_eq!(list_data["history_cursor"]["redo_count"], 0);

    let u1 = bridge.cmd_undo_document("doc_desk_undo", 2, None);
    assert!(u1.ok, "undo 1 failed: {:?}", u1.error_message);
    let u1_data = u1.data.as_ref().ok_or("missing u1 data")?;
    assert_eq!(u1_data["document"]["meta"]["title"], "Step 2");
    assert_eq!(u1_data["history_cursor"]["can_undo"], true);
    assert_eq!(u1_data["history_cursor"]["can_redo"], true);
    assert_eq!(u1_data["history_cursor"]["redo_count"], 1);

    let u2 = bridge.cmd_undo_document("doc_desk_undo", 3, None);
    assert!(u2.ok);
    let u2_data = u2.data.as_ref().ok_or("missing u2 data")?;
    assert_eq!(u2_data["document"]["meta"]["title"], "Step 1");
    assert_eq!(u2_data["history_cursor"]["can_undo"], false);
    assert_eq!(u2_data["history_cursor"]["redo_count"], 2);

    let u3 = bridge.cmd_undo_document("doc_desk_undo", 4, None);
    assert!(!u3.ok);
    assert_eq!(u3.error_code.as_deref(), Some("APP_CANNOT_UNDO"));

    let r1 = bridge.cmd_redo_document("doc_desk_undo", 4, None);
    assert!(r1.ok);
    assert_eq!(
        r1.data
            .as_ref()
            .and_then(|d| d["document"]["meta"]["title"].as_str()),
        Some("Step 2")
    );

    let r2 = bridge.cmd_redo_document("doc_desk_undo", 5, None);
    assert!(r2.ok);
    let r2_data = r2.data.as_ref().ok_or("missing r2 data")?;
    assert_eq!(r2_data["document"]["meta"]["title"], "Step 3");
    assert_eq!(r2_data["history_cursor"]["can_redo"], false);

    let r3 = bridge.cmd_redo_document("doc_desk_undo", 6, None);
    assert!(!r3.ok);
    assert_eq!(r3.error_code.as_deref(), Some("APP_CANNOT_REDO"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn desktop_ipc_page_crud_layout_page_id_and_move_node_parent_parity(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_test_dir("pages_move_r17_c1");
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);

    let sample = bridge.cmd_create_from_sample("ha_three_tier", None, None);
    assert!(sample.ok, "sample failed: {:?}", sample.error_message);
    let doc: ArchitectureDocument = serde_json::from_value(
        sample
            .data
            .as_ref()
            .map(|d| d["document"].clone())
            .unwrap_or_default(),
    )?;
    let doc_id = doc.meta.id.clone();
    let mut rev = doc.document_revision;

    // 1. Add page
    let added_page = bridge.cmd_add_page(&doc_id, rev, "DR Failover", Some("TB"));
    assert!(
        added_page.ok,
        "add_page failed: {:?}",
        added_page.error_message
    );
    let add_data = added_page.data.as_ref().ok_or("missing add_page data")?;
    let page2_id = add_data["page_id"]
        .as_str()
        .ok_or("missing page_id")?
        .to_string();
    rev = add_data["document_revision"].as_u64().unwrap_or(rev);
    assert_eq!(
        add_data["document"]["pages"].as_array().map(Vec::len),
        Some(2)
    );

    // 2. Rename page
    let renamed = bridge.cmd_rename_page(&doc_id, &page2_id, rev, "DR Region");
    assert!(
        renamed.ok,
        "rename_page failed: {:?}",
        renamed.error_message
    );
    let ren_data = renamed.data.as_ref().ok_or("missing rename data")?;
    rev = ren_data["document_revision"].as_u64().unwrap_or(rev);
    assert_eq!(ren_data["document"]["pages"][1]["name"], "DR Region");

    // 3. Layout document scoped to page_id (and reject unknown page_id)
    let scoped_layout = bridge.cmd_layout_document(&doc_id, Some(&page2_id));
    assert!(
        scoped_layout.ok,
        "scoped layout failed: {:?}",
        scoped_layout.error_message
    );
    let layouts = scoped_layout
        .data
        .as_ref()
        .and_then(|d| d["layouts"].as_array())
        .ok_or("missing layouts")?;
    assert_eq!(layouts.len(), 1);
    assert_eq!(layouts[0]["page_id"], page2_id);

    let missing_page_layout = bridge.cmd_layout_document(&doc_id, Some("nonexistent_page"));
    assert!(!missing_page_layout.ok);

    // 4. MoveNodeParentAtomic on main page
    let main_page_id = doc.pages[0].id.clone();
    let target_node_id = doc.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.parent.is_some())
        .or_else(|| doc.pages[0].topology.nodes.first())
        .map(|n| n.id.clone())
        .ok_or("expected at least one node in ha_three_tier")?;
    let moved = bridge.cmd_move_node_parent_atomic(
        &doc_id,
        &MoveNodeParentRequest {
            expected_document_revision: rev,
            page_id: main_page_id.clone(),
            node_id: target_node_id.clone(),
            new_parent_id: None,
            pin_position: Some(p2a_schema::layout::Point2D { x: 120.0, y: 140.0 }),
            request_id: Some("req_move_desk".to_string()),
        },
    );
    assert!(
        moved.ok,
        "move_node_parent failed: {:?}",
        moved.error_message
    );
    let moved_data = moved.data.as_ref().ok_or("missing moved data")?;
    assert_eq!(moved_data["node_id"], target_node_id);
    assert!(moved_data["new_parent_id"].is_null());
    rev = moved_data["summary"]["document_revision"]
        .as_u64()
        .unwrap_or(rev);

    // 5. Populate page2, then verify non-empty delete requires approval and succeeds when approved
    let added_elem = bridge.cmd_add_element_atomic(
        &doc_id,
        &AddElementRequest {
            expected_document_revision: rev,
            page_id: Some(page2_id.clone()),
            element_type: AddElementType::Node,
            catalog_entry_id: Some("service:storage:amazon-simple-storage-service".to_string()),
            slug: Some("amazon-simple-storage-service".to_string()),
            container_kind: None,
            label: Some("DR Bucket".to_string()),
            subtitle: None,
            preferred_parent_id: None,
            quick_connect_from: None,
            pin_position: None,
            request_id: Some("req_p2_s3".to_string()),
        },
    );
    assert!(added_elem.ok);
    rev = added_elem
        .data
        .as_ref()
        .and_then(|d| d["summary"]["document_revision"].as_u64())
        .unwrap_or(rev);

    let unapproved_del = bridge.cmd_delete_page(&doc_id, &page2_id, rev, false, None);
    assert!(!unapproved_del.ok);
    assert_eq!(
        unapproved_del.error_code.as_deref(),
        Some("APP_APPROVAL_REQUIRED")
    );

    let approved_del = bridge.cmd_delete_page(&doc_id, &page2_id, rev, true, None);
    assert!(
        approved_del.ok,
        "approved delete_page failed: {:?}",
        approved_del.error_message
    );
    rev = approved_del
        .data
        .as_ref()
        .and_then(|d| d["document_revision"].as_u64())
        .unwrap_or(rev);
    assert_eq!(
        approved_del
            .data
            .as_ref()
            .and_then(|d| d["document"]["pages"].as_array())
            .map(Vec::len),
        Some(1)
    );

    // 6. Deleting sole remaining page is rejected
    let last_page_del = bridge.cmd_delete_page(&doc_id, &main_page_id, rev, true, None);
    assert!(!last_page_del.ok);
    assert_eq!(
        last_page_del.error_code.as_deref(),
        Some("APP_CANNOT_DELETE_LAST_PAGE")
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn desktop_ipc_workspace_iac_files_and_drift_sync_parity() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = temp_test_dir("drift_path_r17_c1");
    let iac_dir = dir.join("infra");
    std::fs::create_dir_all(&iac_dir)?;
    std::fs::write(
        iac_dir.join("main.tf"),
        "resource \"aws_s3_bucket\" \"uploads\" {\n  bucket = \"desktop-drift-uploads\"\n}\n",
    )?;

    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);

    let files_resp = bridge.cmd_list_workspace_iac_files();
    assert!(
        files_resp.ok,
        "list_workspace_iac_files failed: {:?}",
        files_resp.error_message
    );
    let files = files_resp
        .data
        .as_ref()
        .and_then(|d| d["files"].as_array())
        .ok_or("missing files array")?;
    assert!(files
        .iter()
        .any(|f| f["rel_path"].as_str() == Some("infra/main.tf")));

    let sample = bridge.cmd_create_from_sample("ha_three_tier", None, None);
    assert!(sample.ok);
    let doc_id = sample
        .data
        .as_ref()
        .and_then(|d| d["summary"]["id"].as_str())
        .ok_or("missing doc_id")?
        .to_string();

    let compared = bridge.cmd_compare_drift_path(&doc_id, "infra/main.tf", Some("terraform"), None);
    assert!(
        compared.ok,
        "compare_drift_path failed: {:?}",
        compared.error_message
    );
    let cmp_data = compared.data.as_ref().ok_or("missing compare data")?;
    assert_eq!(cmp_data["requires_approval"], true);
    let proposal_id = cmp_data["proposal_id"]
        .as_str()
        .ok_or("missing proposal_id")?
        .to_string();
    let expected_rev = cmp_data["document_revision"]
        .as_u64()
        .ok_or("missing rev")?;
    let base_fp = cmp_data["base_topology_fingerprint"]
        .as_str()
        .ok_or("missing base_topology_fingerprint")?
        .to_string();
    let token: prompt2aws_desktop::ApprovalToken =
        serde_json::from_value(cmp_data["approval_token"].clone())?;

    let applied = bridge.cmd_apply_drift_sync(
        &doc_id,
        DesktopDriftSyncApplyRequest {
            direction: DriftSyncDirection::IacToDiagram,
            proposal_id,
            expected_document_revision: expected_rev,
            base_topology_fingerprint: base_fp,
            approval_token: token,
            request_id: Some("desk_drift_apply_1".to_string()),
            target_rel_path: None,
        },
    );
    assert!(
        applied.ok,
        "apply_drift_sync failed: {:?}",
        applied.error_message
    );
    assert_eq!(
        applied
            .data
            .as_ref()
            .and_then(|d| d["outcome"]["direction"].as_str()),
        Some("iac_to_diagram")
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

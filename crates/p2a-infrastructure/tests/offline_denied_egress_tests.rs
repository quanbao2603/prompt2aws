//! Milestone R17-C3: Cold-start denied-egress offline local-first integration tests.
//!
//! Proves that a cold-start `AppContainer::build` against a fresh workspace directory with
//! `disable_os_keyring: true`, `use_embedded_catalog_only: true`, no external DB/Docker/AWS/AI,
//! and a deny-all `OutboundNetPolicy` executes the full local-first core lifecycle offline and
//! fails closed on online-only calls without attempting network egress.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

use p2a_adapters::catalog_sync::net::fetch_with_policy_bounded;
use p2a_adapters::MiniStackDiscoveryAdapter;
use p2a_application::{
    parse_guardrail_policy, AddElementRequest, AddElementType, ApplicationError,
    CanonicalExportFormat, CreateFromSampleRequest, DeletePageWithApprovalRequest,
    DocumentExportRequest, DriftComparePathRequest, DuplicateElementsRequest,
    ExportArchitectureRequest, ExportFormat, IacTargetFormat, MoveNodeParentRequest,
    ProbeModelRequest, QuickConnectFrom, RenderArchitectureRequest, ResolveAiProviderRequest,
    SaveModelProfileRequest,
};
use p2a_catalog::CatalogAssetMode;
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::{
    ApprovalActor, CloudDiscoveryPort, CloudDiscoveryTargetRequest, DiscoveryRequest,
    NeverCancelled, PortErrorCategory,
};
use p2a_schema::layout::Point2D;
use p2a_schema::profiles::SimulationRunStatus;
use p2a_schema::{parse_yaml, ArchitectureDocument, FlowDirection};
use p2a_security::OutboundNetPolicy;
use p2a_simulation::SimulationConfig;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!("p2a_r17_c3_{label}_{}_{nanos}", std::process::id()))
}

fn deny_all_egress_policy() -> OutboundNetPolicy {
    OutboundNetPolicy::with_allowed_https_hosts(Vec::new(), false)
}

fn cold_start_offline_config(workspace_dir: &Path) -> AppContainerConfig {
    let db_path = workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite");
    AppContainerConfig {
        config: P2aConfig {
            workspace_dir: workspace_dir.to_path_buf(),
            db_path,
            catalog_dir: Some(workspace_dir.join("icons_cache")),
            ..Default::default()
        },
        iac_cli_binary: None,
        outbound_net_policy_override: Some(deny_all_egress_policy()),
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    }
}

struct EgressTrapServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    _handle: thread::JoinHandle<()>,
}

impl Drop for EgressTrapServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.addr);
    }
}

fn spawn_egress_trap_server() -> Result<EgressTrapServer, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let hits_srv = Arc::clone(&hits);
    let stop_srv = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        while let Ok((mut sock, _)) = listener.accept() {
            if stop_srv.load(Ordering::SeqCst) {
                break;
            }
            hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(
                b"HTTP/1.1 500 Trap Hit\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    Ok(EgressTrapServer {
        addr,
        hits,
        stop,
        _handle: handle,
    })
}

#[test]
fn cold_start_denied_egress_full_offline_local_first_lifecycle() -> TestResult {
    let ws_dir = unique_temp_dir("offline_lifecycle");
    let _ = fs::remove_dir_all(&ws_dir);

    let cfg = cold_start_offline_config(&ws_dir);
    let expected_db_path = cfg.config.db_path.clone();
    let container = AppContainer::build(cfg)?;
    assert!(
        expected_db_path.is_file(),
        "cold-start offline container must initialize local SQLite WAL file"
    );
    assert!(
        ws_dir
            .join(".prompt2aws")
            .join(".approval_hmac_key")
            .is_file(),
        "cold-start offline container must initialize workspace HMAC approval key"
    );

    let services = container.services();
    assert_eq!(
        services.catalog.asset_mode(),
        CatalogAssetMode::MetadataOnly
    );
    assert!(!services.catalog.snapshot().catalog().icons.is_empty());

    let now = 1_733_670_000u64;
    let actor = ApprovalActor::WebUser;
    let docs = services.document_commands();
    let queries = services.document_queries();
    let pages = services.page_commands();
    let history = services.version_history();
    let render = services.render_export();
    let gov = services.governance_drift();

    // 1. Create a brand-new project document offline & verify SQLite persistence.
    let new_doc = parse_yaml(
        r#"schema_version: 1
meta:
  id: "offline_core_proj"
  title: "Offline Local-First Core Project"
  default_region: "us-east-1"
pages:
  - id: "page_main"
    name: "Primary Tier"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers: []
      nodes: []
      edges: []
"#,
    )?;
    let (saved_sum, _ver0) =
        docs.save_document(None, &new_doc, &actor, "Initial offline project", None, now)?;
    assert_eq!(saved_sum.id, "offline_core_proj");
    assert_eq!(saved_sum.document_revision, 0);
    assert!(queries
        .list_documents()?
        .iter()
        .any(|d| d.id == "offline_core_proj"));

    // Create from built-in sample offline.
    let sample = docs.create_from_sample(
        CreateFromSampleRequest {
            sample_id: "ha_three_tier".to_string(),
            document_id: Some("offline_ha_sample".to_string()),
            title: None,
        },
        &actor,
        now + 1,
    )?;
    assert!(sample.is_example);
    assert!(!sample.rendered.validation.has_errors());
    assert!(!sample.rendered.layouts.is_empty());

    // 2. Multi-page CRUD: add, rename, add temp, delete page.
    let p_add = pages.add_page(
        "offline_core_proj",
        0,
        "Async Workers",
        Some(FlowDirection::Lr),
        &actor,
        now + 2,
    )?;
    assert_eq!(p_add.document.pages.len(), 2);
    assert_eq!(p_add.document.document_revision, 1);
    let page2_id = p_add.page_id;

    let p_ren = pages.rename_page(
        "offline_core_proj",
        1,
        &page2_id,
        "Event Processing",
        &actor,
        now + 3,
    )?;
    assert_eq!(p_ren.document.document_revision, 2);
    assert_eq!(p_ren.document.pages[1].name, "Event Processing");

    let p_tmp = pages.add_page(
        "offline_core_proj",
        2,
        "Temporary Scratch",
        None,
        &actor,
        now + 4,
    )?;
    assert_eq!(p_tmp.document.pages.len(), 3);
    assert_eq!(p_tmp.document.document_revision, 3);
    let tmp_page_id = p_tmp.page_id;

    let p_del = pages.delete_page_with_approval(DeletePageWithApprovalRequest {
        document_id: "offline_core_proj",
        expected_revision: 3,
        page_id: &tmp_page_id,
        actor: &actor,
        approve_non_empty: false,
        approval_token: None,
        now_epoch_secs: now + 5,
    })?;
    assert_eq!(p_del.document.pages.len(), 2);
    assert_eq!(p_del.document.document_revision, 4);

    // 3. Add containers, nodes, edges + duplicate atomic + move node parent + undo/redo.
    let add_cloud = docs.add_element_atomic(
        "offline_core_proj",
        &AddElementRequest {
            expected_document_revision: 4,
            page_id: Some("page_main".to_string()),
            element_type: AddElementType::Container,
            catalog_entry_id: None,
            slug: None,
            container_kind: Some("aws_cloud".to_string()),
            label: Some("AWS Cloud".to_string()),
            subtitle: None,
            preferred_parent_id: None,
            quick_connect_from: None,
            pin_position: None,
            request_id: Some("req-cloud".to_string()),
        },
        &actor,
        now + 6,
        &NeverCancelled,
    )?;
    let cloud_id = add_cloud.added_id;
    assert_eq!(add_cloud.document.document_revision, 5);

    let add_vpc = docs.add_element_atomic(
        "offline_core_proj",
        &AddElementRequest {
            expected_document_revision: 5,
            page_id: Some("page_main".to_string()),
            element_type: AddElementType::Container,
            catalog_entry_id: None,
            slug: None,
            container_kind: Some("vpc".to_string()),
            label: Some("Core VPC".to_string()),
            subtitle: None,
            preferred_parent_id: Some(cloud_id),
            quick_connect_from: None,
            pin_position: None,
            request_id: Some("req-vpc".to_string()),
        },
        &actor,
        now + 7,
        &NeverCancelled,
    )?;
    let vpc_id = add_vpc.added_id;
    assert_eq!(add_vpc.document.document_revision, 6);

    let add_subnet = docs.add_element_atomic(
        "offline_core_proj",
        &AddElementRequest {
            expected_document_revision: 6,
            page_id: Some("page_main".to_string()),
            element_type: AddElementType::Container,
            catalog_entry_id: None,
            slug: None,
            container_kind: Some("private_subnet".to_string()),
            label: Some("App Subnet".to_string()),
            subtitle: None,
            preferred_parent_id: Some(vpc_id.clone()),
            quick_connect_from: None,
            pin_position: None,
            request_id: Some("req-subnet".to_string()),
        },
        &actor,
        now + 8,
        &NeverCancelled,
    )?;
    let subnet_id = add_subnet.added_id;
    assert_eq!(add_subnet.document.document_revision, 7);

    let add_lambda = docs.add_element_atomic(
        "offline_core_proj",
        &AddElementRequest {
            expected_document_revision: 7,
            page_id: Some("page_main".to_string()),
            element_type: AddElementType::Node,
            catalog_entry_id: None,
            slug: Some("aws-lambda".to_string()),
            container_kind: None,
            label: Some("Order Handler".to_string()),
            subtitle: None,
            preferred_parent_id: Some(subnet_id.clone()),
            quick_connect_from: None,
            pin_position: None,
            request_id: Some("req-lambda".to_string()),
        },
        &actor,
        now + 9,
        &NeverCancelled,
    )?;
    let lambda_id = add_lambda.added_id;
    assert_eq!(add_lambda.document.document_revision, 8);

    let add_ddb = docs.add_element_atomic(
        "offline_core_proj",
        &AddElementRequest {
            expected_document_revision: 8,
            page_id: Some("page_main".to_string()),
            element_type: AddElementType::Node,
            catalog_entry_id: None,
            slug: Some("amazon-dynamodb".to_string()),
            container_kind: None,
            label: Some("Orders Table".to_string()),
            subtitle: None,
            preferred_parent_id: Some(vpc_id.clone()),
            quick_connect_from: Some(QuickConnectFrom {
                source_node_id: lambda_id.clone(),
                edge_label: Some("PutItem".to_string()),
            }),
            pin_position: None,
            request_id: Some("req-ddb".to_string()),
        },
        &actor,
        now + 10,
        &NeverCancelled,
    )?;
    assert_eq!(add_ddb.document.document_revision, 9);
    assert!(add_ddb.added_edge_id.is_some());

    // Duplicate atomic in 1 revision.
    let dup = docs.duplicate_elements_atomic(
        "offline_core_proj",
        &DuplicateElementsRequest {
            expected_document_revision: 9,
            source_page_id: Some("page_main".to_string()),
            target_page_id: Some("page_main".to_string()),
            selected_container_ids: Vec::new(),
            selected_node_ids: vec![lambda_id],
            snapshot: None,
            offset_x: 40.0,
            offset_y: 40.0,
            paste_count: 1,
            request_id: Some("req-dup".to_string()),
        },
        &actor,
        now + 11,
        &NeverCancelled,
    )?;
    assert_eq!(dup.document.document_revision, 10);
    assert_eq!(dup.duplicated_ids.len(), 1);
    let dup_lambda_id = dup.duplicated_ids[0].id.clone();

    // Move duplicated node parent from PrivateSubnet -> VPC with optional pin.
    let moved = docs.move_node_parent_atomic(
        "offline_core_proj",
        &MoveNodeParentRequest {
            expected_document_revision: 10,
            page_id: "page_main".to_string(),
            node_id: dup_lambda_id.clone(),
            new_parent_id: Some(vpc_id.clone()),
            pin_position: Some(Point2D { x: 180.0, y: 220.0 }),
            request_id: Some("req-move".to_string()),
        },
        &actor,
        now + 12,
        &NeverCancelled,
    )?;
    assert_eq!(moved.document.document_revision, 11);
    let moved_node = moved.document.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == dup_lambda_id)
        .ok_or("moved node missing")?;
    assert_eq!(moved_node.parent.as_deref(), Some(vpc_id.as_str()));

    // Undo x2 -> Redo x2
    let u1 = history.undo_document("offline_core_proj", 11, &actor, None, now + 13)?;
    assert_eq!(u1.document.document_revision, 12);
    let u2 = history.undo_document("offline_core_proj", 12, &actor, None, now + 14)?;
    assert_eq!(u2.document.document_revision, 13);
    assert_eq!(u2.document.pages[0].topology.nodes.len(), 2);

    let hist = history.get_history_state("offline_core_proj")?;
    assert!(hist.can_undo);
    assert!(hist.can_redo);

    let r1 = history.redo_document("offline_core_proj", 13, &actor, None, now + 15)?;
    assert_eq!(r1.document.document_revision, 14);
    let r2 = history.redo_document("offline_core_proj", 14, &actor, None, now + 16)?;
    assert_eq!(r2.document.document_revision, 15);
    let final_doc = r2.document;
    let restored_moved = final_doc.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == dup_lambda_id)
        .ok_or("re-applied moved node missing")?;
    assert_eq!(restored_moved.parent.as_deref(), Some(vpc_id.as_str()));
    assert!(final_doc.pages[0]
        .layout_overrides
        .nodes
        .contains_key(&dup_lambda_id));
    assert_ne!(restored_moved.parent.as_deref(), Some(subnet_id.as_str()));

    // 4. Validate (`ArchitectureValidator` + Well-Architected `review_document`).
    let snap = services.catalog.snapshot();
    let direct_val =
        ArchitectureValidator::new(&snap).validate(&final_doc, ValidatorOptions::default());
    assert!(
        !direct_val.has_errors(),
        "validator errors: {:?}",
        direct_val.issues
    );
    let svc_val = services
        .validator
        .validate_document(&final_doc, ValidatorOptions::default());
    assert!(!svc_val.has_errors());

    let review_bundle = services.governance.review_document(
        &final_doc,
        Some(500.0),
        Vec::new(),
        now + 17,
        false,
        false,
    )?;
    assert!(!review_bundle.review.ruleset_hash.is_empty());
    assert!(!review_bundle.review.findings.is_empty());
    assert!(!review_bundle.markdown_report.is_empty());
    assert!(review_bundle.pricing.total_monthly_usd_est >= 0.0);

    // 5. Rust layout (`RenderArchitecture`).
    let rendered = render.render_architecture(
        &final_doc,
        &RenderArchitectureRequest::default(),
        &NeverCancelled,
    )?;
    assert_eq!(rendered.layouts.len(), 2);
    assert_eq!(rendered.layouts[0].containers.len(), 3);
    assert_eq!(rendered.layouts[0].nodes.len(), 3);
    assert_eq!(rendered.layouts[0].edges.len(), 1);

    // 6. Local bounded simulation (`SimulateArchitecture`).
    let sim = services.simulation.simulate_architecture(
        &final_doc,
        &SimulationConfig {
            seed: 42,
            initial_requests: 80,
            max_events: 4_000,
            ..Default::default()
        },
        ValidatorOptions::default(),
        &NeverCancelled,
    )?;
    assert_eq!(sim.provenance.seed, 42);
    assert_eq!(sim.run.status, SimulationRunStatus::Succeeded);
    assert!(!sim.run.metrics.is_empty());

    // 7. Export to SVG (zero `<foreignObject>`), Draw.io `mxfile` XML, Mermaid, JSON, YAML.
    let svg = render.export_architecture(
        &final_doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Svg,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let svg_text = svg.output.as_str()?;
    assert!(svg_text.contains("<svg"));
    assert!(
        !svg_text.contains("<foreignObject") && !svg_text.contains("foreignObject"),
        "SVG export MUST NOT contain <foreignObject>"
    );

    let drawio = render.export_architecture(
        &final_doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Drawio,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let drawio_xml = drawio.output.as_str()?;
    assert!(drawio_xml.contains("<mxfile") && drawio_xml.contains("<mxGraphModel"));

    let drawio_multi = render.export_document(
        &final_doc,
        &DocumentExportRequest {
            format: CanonicalExportFormat::DrawioMultipage,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let drawio_multi_xml = drawio_multi.output.as_str()?;
    assert!(drawio_multi_xml.contains("<mxfile"));
    assert_eq!(drawio_multi_xml.matches("<diagram ").count(), 2);

    let mermaid = render.export_architecture(
        &final_doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Mermaid,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let mermaid_text = mermaid.output.as_str()?;
    assert!(
        mermaid_text.contains("flowchart") || mermaid_text.contains("graph "),
        "unexpected mermaid output: {mermaid_text}"
    );

    let json_exp = render.export_document(
        &final_doc,
        &DocumentExportRequest {
            format: CanonicalExportFormat::Json,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let parsed_json: ArchitectureDocument = serde_json::from_str(json_exp.output.as_str()?)?;
    assert_eq!(parsed_json.meta.id, "offline_core_proj");

    let yaml_exp = render.export_document(
        &final_doc,
        &DocumentExportRequest {
            format: CanonicalExportFormat::Yaml,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let parsed_yaml = parse_yaml(yaml_exp.output.as_str()?)?;
    assert_eq!(parsed_yaml.meta.id, "offline_core_proj");

    // 8. Generate Terraform + CloudFormation + CDK IaC baseline + offline IaC validation & drift compare.
    let tf_bundle = services.iac.generate_iac_bundle(
        &final_doc,
        Some("page_main"),
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
    )?;
    let tf_main = tf_bundle
        .files
        .get("main.tf")
        .ok_or("missing Terraform main.tf")?;
    assert!(tf_main.contains("aws_lambda_function") || tf_main.contains("aws_dynamodb_table"));

    let cfn_bundle = services.iac.generate_iac_bundle(
        &final_doc,
        Some("page_main"),
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )?;
    assert!(!cfn_bundle.files.is_empty());
    let cfn_body: String = cfn_bundle
        .files
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(cfn_body.contains("AWSTemplateFormatVersion"));

    let cdk_bundle = services.iac.generate_iac_bundle(
        &final_doc,
        Some("page_main"),
        IacTargetFormat::CdkTypeScript,
        ValidatorOptions::default(),
    )?;
    assert!(!cdk_bundle.files.is_empty());
    let cdk_body: String = cdk_bundle
        .files
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(cdk_body.contains("Stack") || cdk_body.contains("Construct"));

    let hcl_rep = services.iac.validate_hcl_offline(&tf_bundle.files);
    assert!(
        hcl_rep.valid,
        "offline HCL validation diagnostics: {:?}",
        hcl_rep.diagnostics
    );

    let comparison = services.governance.compare_diagram_against_iac(
        &final_doc,
        "terraform",
        "offline-baseline",
        tf_main,
        parse_guardrail_policy(Some("manual_approval_merge")),
        "2026-12-08T00:00:00Z",
    )?;
    assert_eq!(comparison.drift.source_id, "offline-baseline");

    // Stage generated Terraform to workspace and run workspace-relative path drift comparison offline.
    let staged_bytes: BTreeMap<String, Vec<u8>> = tf_bundle
        .files
        .iter()
        .map(|(k, v)| (k.clone(), v.as_bytes().to_vec()))
        .collect();
    container.write_directory_staged(Path::new("infra"), &staged_bytes)?;
    let iac_files = gov.list_workspace_iac_files()?;
    assert!(iac_files.iter().any(|f| f.rel_path == "infra/main.tf"));
    let path_drift = gov.compare_drift_from_workspace_path(&DriftComparePathRequest {
        document_id: "offline_core_proj".to_string(),
        rel_path: "infra/main.tf".to_string(),
        source_kind: Some("terraform".to_string()),
        policy: Some("manual_approval_merge".to_string()),
        actor: actor.clone(),
        nonce: "nonce_c3_drift".to_string(),
        now_epoch_secs: now + 18,
        page_id: None,
    })?;
    assert_eq!(path_drift.document_id, "offline_core_proj");

    // 9. Reboot a second cold-start offline container on the same workspace and verify state survived.
    drop(services);
    drop(container);

    let container2 = AppContainer::build(cold_start_offline_config(&ws_dir))?;
    let reopened = container2
        .services()
        .document_queries()
        .get_document("offline_core_proj")?
        .ok_or("reopened document missing after cold restart")?;
    assert_eq!(reopened.document_revision, 15);
    let hist2 = container2
        .services()
        .version_history()
        .get_history_state("offline_core_proj")?;
    assert!(hist2.can_undo);
    assert!(!hist2.can_redo);

    drop(container2);
    let _ = fs::remove_dir_all(&ws_dir);
    Ok(())
}

#[tokio::test]
async fn denied_egress_blocks_online_ai_cloud_and_icon_sync_without_network_egress() -> TestResult {
    let ws_dir = unique_temp_dir("denied_egress");
    let _ = fs::remove_dir_all(&ws_dir);

    let trap = spawn_egress_trap_server()?;
    let deny_policy = deny_all_egress_policy();
    let container = AppContainer::build(cold_start_offline_config(&ws_dir))?;
    let services = container.services();

    // 1. AI HTTP denied egress: openai, gemini, openai_compatible, anthropic_compatible, ollama
    //    MUST fail closed with PolicyDenied / invalid_url and 0 TCP connections to the trap socket.
    let ollama_trap_url = format!("http://127.0.0.1:{}", trap.addr.port());
    for (proto, url) in [
        ("openai", None),
        ("gemini", None),
        ("openai_compatible", Some("https://openrouter.ai/api/v1")),
        ("anthropic_compatible", Some("https://api.anthropic.com/v1")),
        ("ollama", Some(ollama_trap_url.as_str())),
    ] {
        let probe = services
            .models
            .probe_provider(
                ProbeModelRequest {
                    profile_id: None,
                    protocol_or_provider: proto.to_string(),
                    model_id: Some("test-model".to_string()),
                    base_url: url.map(str::to_string),
                    aws_region: None,
                    inline_api_key: Some("sk-offline-dummy-key".to_string()),
                    use_session_byok_fallback: false,
                    reasoning_effort: None,
                },
                &NeverCancelled,
            )
            .await?;
        assert!(!probe.ok, "{proto} probe MUST fail under denied egress");
        assert_eq!(probe.status, "invalid_url", "probe={probe:?}");
    }

    // `save_profile` with remote HTTPS URL is rejected by the injected deny-all policy.
    let save_err = services.models.save_profile(
        SaveModelProfileRequest {
            id: Some("blocked_remote".to_string()),
            provider_preset: "openrouter".to_string(),
            protocol: "openai_compatible".to_string(),
            model_id: "test-model".to_string(),
            api_key: Some("sk-offline-dummy".to_string()),
            clear_api_key: false,
            base_url: Some("https://openrouter.ai/api/v1".to_string()),
            ..Default::default()
        },
        1_733_670_000_000,
    );
    assert!(matches!(
        save_err,
        Err(ApplicationError::InvalidInput {
            code: "MODEL_INVALID_URL",
            ..
        })
    ));

    // `resolve_provider_for_request` + `complete_structured` fails closed with PolicyDenied (0 hits).
    for proto in ["openai", "gemini"] {
        services
            .models
            .upsert_byok_key(proto, Some("sk-offline-dummy"), None)?;
        let resolved = services
            .models
            .resolve_provider_for_request(ResolveAiProviderRequest {
                provider: Some(proto.to_string()),
                ..Default::default()
            })?;
        let comp_err = resolved
            .provider
            .complete(
                p2a_ports::AiCompletionRequest {
                    request_id: format!("req-offline-{proto}"),
                    model: None,
                    system_prompt: "test".to_string(),
                    user_prompt: "hello".to_string(),
                    max_output_tokens: 16,
                    temperature_tenths: 0,
                    expect_json: false,
                    image_attachments: Vec::new(),
                    reasoning_effort: None,
                },
                p2a_ports::AiExecutionHooks::default(),
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or_else(|| format!("expected PolicyDenied from {proto} under denied egress"))?;
        assert_eq!(
            comp_err.category,
            PortErrorCategory::PolicyDenied,
            "unexpected error for {proto}: {comp_err:?}"
        );
        let _ = services.models.delete_byok_key(proto)?;
    }

    for proto in ["openai_compatible", "anthropic_compatible"] {
        let res = services
            .models
            .resolve_provider_for_request(ResolveAiProviderRequest {
                provider: Some(proto.to_string()),
                custom_base_url: Some("https://openrouter.ai/api/v1".to_string()),
                ..Default::default()
            });
        let err = match res {
            Ok(_) => {
                return Err(format!("{proto} build_provider should fail under deny policy").into())
            }
            Err(e) => e,
        };
        assert!(
            matches!(
                err,
                ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
            ),
            "expected PolicyDenied for {proto}, got: {err:?}"
        );
    }

    let ollama_res = services
        .models
        .resolve_provider_for_request(ResolveAiProviderRequest {
            provider: Some("ollama".to_string()),
            ollama_endpoint: Some(format!("http://127.0.0.1:{}/api/chat", trap.addr.port())),
            ..Default::default()
        });
    let ollama_err = match ollama_res {
        Ok(_) => return Err("ollama build_provider should fail fast under deny policy".into()),
        Err(e) => e,
    };
    assert!(
        matches!(
            ollama_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ),
        "expected PolicyDenied for ollama, got: {ollama_err:?}"
    );

    // Offline mock AI provider still works with zero network egress.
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

    // 2. Cloud discovery denied egress:
    //    - `ministack-live` targeting non-4566 loopback or remote host fails with PolicyDenied (0 hits).
    //    - `MiniStackDiscoveryAdapter` with deny-all policy fails with PolicyDenied (0 hits).
    //    - `aws-live` fails closed under non-aws-live (NotSupported) and under aws-live+deny policy (PolicyDenied).
    let mini_remote_err = services
        .cloud_pricing()
        .discover_cloud_preview(
            &CloudDiscoveryTargetRequest {
                target: "ministack-live".to_string(),
                region: "us-east-1".to_string(),
                profile: None,
                ministack_endpoint: Some("https://remote.example.com".to_string()),
                ephemeral_credentials: None,
            },
            DiscoveryRequest::default(),
            None,
            "doc_mini_remote",
            &NeverCancelled,
        )
        .await
        .err()
        .ok_or("expected PolicyDenied for remote ministack-live endpoint")?;
    assert!(matches!(
        mini_remote_err,
        ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
    ));

    let mini_trap_err = services
        .cloud_pricing()
        .discover_cloud_preview(
            &CloudDiscoveryTargetRequest {
                target: "ministack-live".to_string(),
                region: "us-east-1".to_string(),
                profile: None,
                ministack_endpoint: Some(format!("http://127.0.0.1:{}", trap.addr.port())),
                ephemeral_credentials: None,
            },
            DiscoveryRequest::default(),
            None,
            "doc_mini_trap",
            &NeverCancelled,
        )
        .await
        .err()
        .ok_or("expected PolicyDenied for non-allowlisted loopback ministack port")?;
    assert!(matches!(
        mini_trap_err,
        ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
    ));

    let direct_mini = MiniStackDiscoveryAdapter::new_with_policy(
        format!("http://127.0.0.1:{}", trap.addr.port()),
        deny_policy.clone(),
    );
    let direct_mini_err = direct_mini
        .discover(DiscoveryRequest::default(), &NeverCancelled)
        .await
        .err()
        .ok_or("expected PolicyDenied from MiniStackDiscoveryAdapter under deny-all policy")?;
    assert_eq!(direct_mini_err.category, PortErrorCategory::PolicyDenied);

    #[cfg(feature = "aws-live")]
    {
        use p2a_adapters::{AwsCredentials, AwsLiveConfig, AwsLiveDiscoveryAdapter};
        use p2a_ports::SecretString;
        let container_aws_err = services
            .cloud_pricing()
            .discover_cloud_preview(
                &CloudDiscoveryTargetRequest {
                    target: "aws-live".to_string(),
                    region: "us-east-1".to_string(),
                    profile: None,
                    ministack_endpoint: None,
                    ephemeral_credentials: None,
                },
                DiscoveryRequest::default(),
                None,
                "doc_aws_denied",
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or("expected PolicyDenied from container aws-live under deny-all policy")?;
        assert!(matches!(
            container_aws_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ));

        let aws_cfg = AwsLiveConfig::new("us-east-1", None)
            .with_endpoint_override(format!("http://127.0.0.1:{}", trap.addr.port()))
            .with_net_policy(deny_policy.clone())
            .with_test_credentials(AwsCredentials {
                access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
                secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
                session_token: None,
            });
        let aws_err = AwsLiveDiscoveryAdapter::new(aws_cfg)
            .discover(DiscoveryRequest::default(), &NeverCancelled)
            .await
            .err()
            .ok_or("expected PolicyDenied from AwsLiveDiscoveryAdapter under deny-all policy")?;
        assert_eq!(aws_err.category, PortErrorCategory::PolicyDenied);
    }
    #[cfg(not(feature = "aws-live"))]
    {
        let aws_err = services
            .cloud_pricing()
            .discover_cloud_preview(
                &CloudDiscoveryTargetRequest {
                    target: "aws-live".to_string(),
                    region: "us-east-1".to_string(),
                    profile: None,
                    ministack_endpoint: None,
                    ephemeral_credentials: None,
                },
                DiscoveryRequest::default(),
                None,
                "doc_aws_off",
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or("expected NotSupported for aws-live without feature")?;
        assert!(matches!(
            aws_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::NotSupported
        ));
    }

    // Offline mock cloud discovery still works offline.
    let mock_disc = services
        .cloud_pricing()
        .discover_cloud_preview(
            &CloudDiscoveryTargetRequest {
                target: "mock".to_string(),
                region: "us-east-1".to_string(),
                profile: None,
                ministack_endpoint: None,
                ephemeral_credentials: None,
            },
            DiscoveryRequest::default(),
            None,
            "doc_mock_disc",
            &NeverCancelled,
        )
        .await?;
    assert!(mock_disc.requires_approval);
    assert!(!mock_disc.proposed_document.pages.is_empty());

    // 3. Icon sync denied egress: both container `services.catalog.sync_official_icons` AND
    //    `fetch_with_policy_bounded` against remote AWS icon host / trap loopback MUST fail closed
    //    with PolicyDenied (0 hits).
    let container_sync_err = services
        .catalog
        .sync_official_icons(&NeverCancelled)
        .err()
        .ok_or("expected PolicyDenied from container sync_official_icons under deny-all policy")?;
    assert!(
        matches!(
            container_sync_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ),
        "expected PolicyDenied for container sync_official_icons, got: {container_sync_err:?}"
    );

    for url in [
        "https://aws.amazon.com/architecture/icons/".to_string(),
        format!("http://127.0.0.1:{}/icons.zip", trap.addr.port()),
    ] {
        let sync_err = fetch_with_policy_bounded(&deny_policy, &url, 1024 * 1024, &NeverCancelled)
            .err()
            .ok_or_else(|| format!("expected PolicyDenied for icon sync URL '{url}'"))?;
        assert!(
            sync_err.category == PortErrorCategory::PolicyDenied,
            "expected PolicyDenied for {url}, got: {sync_err:?}"
        );
    }

    assert_eq!(
        trap.hits.load(Ordering::SeqCst),
        0,
        "denied-egress policy MUST block before attempting any TCP connection"
    );

    drop(container);
    let _ = fs::remove_dir_all(&ws_dir);
    Ok(())
}

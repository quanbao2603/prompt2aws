//! Tests proving Round 2 quality self-healing operates surgically on `r1_doc`
//! (instead of regenerating from `ctx.base_doc`) and rejects node/edge drops or
//! trust/edge boundary regressions.

use std::collections::{BTreeMap, VecDeque};
use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use p2a_ai::healer::{
    run_semantic_healing_request, HealRoundOutcome, SemanticHealConfig, SemanticHealRequest,
    SemanticHealStatus,
};
use p2a_ai::NoopProgressSink;
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, NetworkState,
    NeverCancelled, PortError, PortErrorCategory, TokenUsage,
};
use p2a_schema::layout::{LayoutOverrides, NodeLayoutOverride};
use p2a_schema::model::{
    ArchitecturePage, CatalogRef, Container, ContainerKind, DocumentMeta, FlowDirection, Node,
    NodeKind, Topology,
};
use p2a_schema::{
    fingerprint_topology, AiSelection, ArchitectureDocument, CatalogEntryKind, AWS_CATALOG_ID,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};
use p2a_validator::validator_codes;

type TestResult = Result<(), Box<dyn Error>>;

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("future returned Pending in single-poll test executor".into()),
    }
}

fn empty_doc(page_id: &str) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "doc_r2_surgical".to_string(),
            title: "Round 2 Surgical Test".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: page_id.to_string(),
            name: "Main".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology::default(),
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    }
}

struct StubProvider {
    replies: Mutex<VecDeque<String>>,
    captured: Mutex<Vec<AiCompletionRequest>>,
}

impl StubProvider {
    fn new(replies: Vec<String>) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
            captured: Mutex::new(Vec::new()),
        }
    }

    fn captured(&self) -> Vec<AiCompletionRequest> {
        self.captured.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl AiProviderPort for StubProvider {
    fn provider_id(&self) -> &str {
        "r2-surgical-stub"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "r2-surgical-stub".to_string(),
            model_id: "stub-model".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-test".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            if let Ok(mut guard) = self.captured.lock() {
                guard.push(request.clone());
            }
            let raw = self
                .replies
                .lock()
                .map_err(|_| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "mutex poisoned",
                        false,
                    )
                })?
                .pop_front()
                .ok_or_else(|| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "no stubbed reply remaining",
                        false,
                    )
                })?;
            let content = if raw.contains("__COPY_FP__") {
                let fp = request
                    .user_prompt
                    .split("\"base_topology_fingerprint\":\"")
                    .nth(1)
                    .and_then(|s| s.split('"').next())
                    .unwrap_or("sha256:missing");
                raw.replace("__COPY_FP__", fp)
            } else {
                raw
            };
            Ok(AiCompletionResponse {
                provider_id: "r2-surgical-stub".to_string(),
                model_id: "stub-model".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(100),
                    output_tokens: Some(120),
                    total_tokens: Some(220),
                },
            })
        })
    }
}

fn r1_with_trust_and_edge_warnings() -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Round 1 baseline with boundary and edge defects",
        "source": { "actor": "ai", "request_id": "r1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "aws_acct", "kind": "aws_account", "label": "Prod Account", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "us-east-1", "parent": "aws_acct" } },
            { "op": "add_node", "node": { "id": "developer", "kind": "actor", "label": "Developer", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "iam_role", "kind": "service", "label": "IAM Role", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:security-identity:aws-identity-and-access-management", "kind": "service", "slug": "aws-identity-and-access-management" } } },
            { "op": "add_node", "node": { "id": "orch_lambda", "kind": "service", "label": "Orchestrator Lambda", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "ssm_param", "kind": "service", "label": "SSM Parameter Store", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:aws-systems-manager", "kind": "service", "slug": "aws-systems-manager" } } },
            { "op": "add_node", "node": { "id": "github_repo", "kind": "external_system", "label": "GitHub Repository" } },
            { "op": "add_edge", "edge": { "id": "e_dev_orch", "from": "developer", "to": "orch_lambda", "label": "Invoke", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_iam_orch", "from": "iam_role", "to": "orch_lambda", "label": "Exec Role", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_ssm", "from": "orch_lambda", "to": "ssm_param", "label": "Read allowlist", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_gh", "from": "orch_lambda", "to": "github_repo", "label": "Branch + commit + PR", "direction": "one_way" } }
        ]
    })
    .to_string()
}

#[test]
fn round2_quality_repair_feeds_r1_doc_and_applies_surgical_patch_without_regenerating() -> TestResult
{
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let starter_fp = fingerprint_topology(&starter)?;

    let r1 = r1_with_trust_and_edge_warnings();
    let r2_surgical = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Lift external/global nodes and fix SSM + GitHub edges surgically",
        "source": { "actor": "ai", "request_id": "r2-surg" },
        "operations": [
            { "op": "move_node_parent", "id": "developer", "parent": null },
            { "op": "move_node_parent", "id": "iam_role", "parent": "aws_acct" },
            { "op": "update_edge", "id": "e_orch_ssm", "changes": { "label": "GetParameter", "description": "Read token via GetParameter SecureString" } },
            { "op": "add_edge", "edge": { "id": "e_orch_gh_read", "from": "orch_lambda", "to": "github_repo", "label": "Read allowlist", "direction": "one_way" } }
        ]
    })
    .to_string();

    let stub = StubProvider::new(vec![r1, r2_surgical]);
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };
    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Build serverless remediation pipeline in us-east-1",
        selection: AiSelection::default(),
        request_id: "req-r2-surgical",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 2);
    assert!(!outcome.validation.has_errors());
    assert_eq!(
        outcome
            .validation
            .warnings()
            .filter(|w| matches!(
                w.code.as_str(),
                validator_codes::BP_EXTERNAL_NODE_INSIDE_AWS_BOUNDARY
                    | validator_codes::BP_GLOBAL_SERVICE_INSIDE_REGION
                    | validator_codes::BP_MISATTRIBUTED_SECRET_EDGE
                    | validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ
            ))
            .count(),
        0,
        "all flagged quality warnings should be resolved: {:?}",
        outcome.validation.issues
    );

    let pass1_doc = outcome
        .pass1_document
        .as_ref()
        .ok_or("expected pass1_document on Round 2 success")?;
    let r1_fp = fingerprint_topology(pass1_doc)?;
    assert_ne!(r1_fp, starter_fp);

    let captured = stub.captured();
    assert_eq!(captured.len(), 2);
    assert!(
        !captured[1].system_prompt.contains("Empty page:"),
        "Round 2 must use surgical patch prompt, not empty-page prompt"
    );
    let (_, r2_wire_str) = captured[1]
        .user_prompt
        .split_once("WIRE CONTEXT (JSON):\n")
        .ok_or("missing Round 2 wire context")?;
    let r2_wire: serde_json::Value = serde_json::from_str(r2_wire_str)?;
    assert_eq!(
        r2_wire["base_topology_fingerprint"].as_str(),
        Some(r1_fp.as_str()),
        "Round 2 WIRE CONTEXT must carry r1_doc fingerprint, not starter ctx.base_doc"
    );
    let r2_wire_nodes = r2_wire["topology"]["nodes"]
        .as_array()
        .ok_or("missing nodes in Round 2 wire context")?;
    assert_eq!(r2_wire_nodes.len(), 5);

    let warning_codes: Vec<&str> = r2_wire["validation_errors"]
        .as_array()
        .ok_or("missing validation_errors")?
        .iter()
        .filter_map(|v| v["code"].as_str())
        .collect();
    assert!(warning_codes.contains(&validator_codes::BP_EXTERNAL_NODE_INSIDE_AWS_BOUNDARY));
    assert!(warning_codes.contains(&validator_codes::BP_GLOBAL_SERVICE_INSIDE_REGION));
    assert!(warning_codes.contains(&validator_codes::BP_MISATTRIBUTED_SECRET_EDGE));
    assert!(warning_codes.contains(&validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ));

    let final_doc = outcome
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document")?;
    let final_page = &final_doc.pages[0];
    assert_eq!(final_page.topology.nodes.len(), 5);
    assert_eq!(final_page.topology.edges.len(), 5);
    let dev = final_page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "developer")
        .ok_or("missing developer")?;
    assert_eq!(dev.parent, None);
    let iam = final_page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "iam_role")
        .ok_or("missing iam_role")?;
    assert_eq!(iam.parent.as_deref(), Some("aws_acct"));
    Ok(())
}

#[test]
fn round2_rejects_node_edge_drops_and_boundary_regressions_falling_back_to_r1() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };

    // Case A: Round 2 tries to delete a valid node (`ssm_param`) while fixing another warning -> rejected.
    let drop_node_r2 = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Drop ssm_param",
        "source": { "actor": "ai", "request_id": "r2-drop-node" },
        "operations": [
            { "op": "move_node_parent", "id": "developer", "parent": null },
            { "op": "move_node_parent", "id": "iam_role", "parent": "aws_acct" },
            { "op": "delete_node", "id": "ssm_param", "cascade": true }
        ]
    })
    .to_string();
    let stub_drop_node = StubProvider::new(vec![r1_with_trust_and_edge_warnings(), drop_node_r2]);
    let out_drop_node = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub_drop_node,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Build serverless pipeline",
        selection: AiSelection::default(),
        request_id: "req-drop-node",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(out_drop_node.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(out_drop_node.rounds_used, 1);
    assert_eq!(
        out_drop_node.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(
        out_drop_node
            .proposed_document
            .as_ref()
            .ok_or("missing r1 fallback")?
            .pages[0]
            .topology
            .nodes
            .len(),
        5
    );

    // Case B: Round 2 deletes an edge without replacing it -> rejected.
    let drop_edge_r2 = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Drop e_orch_ssm",
        "source": { "actor": "ai", "request_id": "r2-drop-edge" },
        "operations": [
            { "op": "move_node_parent", "id": "developer", "parent": null },
            { "op": "delete_edge", "id": "e_orch_ssm" }
        ]
    })
    .to_string();
    let stub_drop_edge = StubProvider::new(vec![r1_with_trust_and_edge_warnings(), drop_edge_r2]);
    let out_drop_edge = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub_drop_edge,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Build serverless pipeline",
        selection: AiSelection::default(),
        request_id: "req-drop-edge",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(out_drop_edge.rounds_used, 1);
    assert_eq!(
        out_drop_edge.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(
        out_drop_edge
            .proposed_document
            .as_ref()
            .ok_or("missing r1 fallback")?
            .pages[0]
            .topology
            .edges
            .len(),
        4
    );

    // Case C: Round 2 fixes 2 warnings (SSM + GitHub read), lowering total warnings,
    // BUT moves `github_repo` inside `aws_cloud` (worsening trust boundary!) -> rejected.
    let trust_regress_r2 = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Fix edges but violate trust boundary",
        "source": { "actor": "ai", "request_id": "r2-trust-regress" },
        "operations": [
            { "op": "move_node_parent", "id": "github_repo", "parent": "aws_cloud" },
            { "op": "update_edge", "id": "e_orch_ssm", "changes": { "label": "GetParameter" } },
            { "op": "add_edge", "edge": { "id": "e_orch_gh_read", "from": "orch_lambda", "to": "github_repo", "label": "Read allowlist", "direction": "one_way" } }
        ]
    })
    .to_string();
    let stub_trust = StubProvider::new(vec![r1_with_trust_and_edge_warnings(), trust_regress_r2]);
    let out_trust = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub_trust,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Build serverless pipeline",
        selection: AiSelection::default(),
        request_id: "req-trust-regress",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(out_trust.rounds_used, 1);
    assert_eq!(
        out_trust.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    let fallback_gh = out_trust
        .proposed_document
        .as_ref()
        .ok_or("missing r1 fallback")?
        .pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "github_repo")
        .ok_or("missing github_repo")?;
    assert_eq!(fallback_gh.parent, None);

    // Case D: Non-empty base_doc with pinned layout_overrides preserves pins through Round 2 surgical fix.
    let mut pinned_base = empty_doc("page_main");
    pinned_base.pages[0].topology.containers.push(Container {
        id: "aws_cloud".to_string(),
        kind: ContainerKind::AwsCloud,
        label: "AWS Cloud".to_string(),
        subtitle: None,
        parent: None,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    });
    pinned_base.pages[0].topology.containers.push(Container {
        id: "region_east".to_string(),
        kind: ContainerKind::Region,
        label: "us-east-1".to_string(),
        subtitle: None,
        parent: Some("aws_cloud".to_string()),
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    });
    pinned_base.pages[0].topology.nodes.push(Node {
        id: "existing_lambda".to_string(),
        kind: NodeKind::Service,
        label: "Existing Lambda".to_string(),
        subtitle: None,
        parent: Some("region_east".to_string()),
        catalog_ref: Some(CatalogRef {
            catalog_id: AWS_CATALOG_ID.to_string(),
            entry_id: "service:compute:aws-lambda".to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("compute".to_string()),
            slug: "aws-lambda".to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    });
    let pinned_layout = NodeLayoutOverride {
        x: Some(420.0),
        y: Some(240.0),
        pinned: true,
        ..Default::default()
    };
    pinned_base.pages[0]
        .layout_overrides
        .nodes
        .insert("existing_lambda".to_string(), pinned_layout.clone());

    let r1_add_misplaced = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Add caller inside aws_cloud",
        "source": { "actor": "ai", "request_id": "pin-r1" },
        "operations": [
            { "op": "add_node", "node": { "id": "caller", "kind": "actor", "label": "Caller", "parent": "aws_cloud" } },
            { "op": "add_edge", "edge": { "id": "e_call_existing", "from": "caller", "to": "existing_lambda", "label": "Invoke", "direction": "one_way" } }
        ]
    })
    .to_string();
    let r2_lift_caller = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Move caller outside aws_cloud",
        "source": { "actor": "ai", "request_id": "pin-r2" },
        "operations": [
            { "op": "move_node_parent", "id": "caller", "parent": null }
        ]
    })
    .to_string();
    let pin_stub = StubProvider::new(vec![r1_add_misplaced, r2_lift_caller]);
    let pin_out = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &pin_stub,
        registry: &registry,
        base_doc: &pinned_base,
        page_id: "page_main",
        user_prompt: "Add external caller",
        selection: AiSelection::default(),
        request_id: "req-pin-r2",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(pin_out.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(pin_out.rounds_used, 2);
    let pin_doc = pin_out
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document")?;
    assert_eq!(
        pin_doc.pages[0]
            .layout_overrides
            .nodes
            .get("existing_lambda"),
        Some(&pinned_layout)
    );
    Ok(())
}

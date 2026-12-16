//! Pure application-layer tests for `patch_topology_with_progress`:
//! 1. Long/UltraLong specs on existing documents elevate default token budget (`32_768` -> `65_536`)
//!    so multi-round self-healing survives `36_066` tokens across two failed rounds and succeeds on Round 3.
//! 2. Emptied existing pages (`0` containers/nodes/edges/annotations) skip stale chat history on
//!    `Long`/`UltraLong` rebuilds while preserving bounded history on non-empty pages and `Standard` prompts.
//! 3. Explicit tight `max_total_tokens` overrides are preserved and `AI_BUDGET_EXCEEDED` surfaces the
//!    prior round's failure reason in `ApplicationError`.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    analyze_spec, AiEgressPolicy, HealRoundOutcome, NoopProgressSink, SemanticHealConfig,
    SemanticHealStatus, SpecTier,
};
use p2a_application::{
    AiArchitectureService, ChatHistoryTurn, DefaultApprovalPolicy, PatchTopologyRequest,
};
use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutOptions;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, ApprovalActor, BoxFuture, CancellationCheck, NetworkState, NeverCancelled,
    PortError, TokenUsage,
};
use p2a_schema::{canonicalize_document, parse_yaml, AiSelection, ArchitectureDocument};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn poll_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("inline mock future must complete immediately".into()),
    }
}

struct ScriptedPatchProvider {
    replies: Mutex<VecDeque<(String, TokenUsage)>>,
    captured_prompts: Mutex<Vec<String>>,
}

impl ScriptedPatchProvider {
    fn new(replies: Vec<(String, TokenUsage)>) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
            captured_prompts: Mutex::new(Vec::new()),
        }
    }

    fn captured_prompts(&self) -> Vec<String> {
        self.captured_prompts
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl AiProviderPort for ScriptedPatchProvider {
    fn provider_id(&self) -> &str {
        "scripted-patch-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "scripted-patch-mock".to_string(),
            model_id: "mock-v1".to_string(),
            supports_structured_json: true,
            supports_streaming: false,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "in-memory".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        if let Ok(mut guard) = self.captured_prompts.lock() {
            guard.push(request.user_prompt.clone());
        }
        let next = self.replies.lock().ok().and_then(|mut q| q.pop_front());
        Box::pin(async move {
            let Some((template, usage)) = next else {
                return Err(PortError::not_supported("unexpected extra provider call"));
            };
            let fp = request
                .user_prompt
                .split("\"base_topology_fingerprint\":\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .unwrap_or("sha256:missing");
            let content = template.replace("__COPY_FP__", fp);
            Ok(AiCompletionResponse {
                provider_id: "scripted-patch-mock".to_string(),
                model_id: "mock-v1".to_string(),
                request_id: request.request_id,
                content,
                usage,
            })
        })
    }
}

fn non_empty_aws_doc() -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let doc = parse_yaml(
        r#"
schema_version: 1
spec_revision: "1.1"
document_revision: 3
meta:
  id: "existing_patch_doc"
  title: "Existing Patch Doc"
  default_region: "us-east-1"
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "region_east", kind: "region", label: "US East", subtitle: "us-east-1", parent: "aws_cloud" }
      nodes:
        - id: "fn_existing"
          kind: "service"
          label: "Existing Lambda"
          parent: "region_east"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            category: "compute"
            slug: "aws-lambda"
      edges: []
"#,
    )?;
    Ok(doc)
}

fn build_long_spec_prompt() -> String {
    format!(
        "# Architecture Specification\n\
         Provision a serverless AWS audit workflow in us-east-1 with Lambda and S3 audit storage.\n\
         {}",
        "Amazon Lambda processes inbound events and writes encrypted audit logs to Amazon S3. "
            .repeat(30)
    )
}

fn empty_ops_patch_json() -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "No-op round output",
        "source": { "actor": "ai", "request_id": "req-noop" },
        "operations": []
    })
    .to_string()
}

fn add_s3_patch_json() -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Add S3 audit bucket",
        "source": { "actor": "ai", "request_id": "req-add-s3" },
        "operations": [
            {
                "op": "add_node",
                "node": {
                    "id": "s3_audit",
                    "kind": "service",
                    "label": "Audit Bucket",
                    "parent": "region_east",
                    "catalog_ref": {
                        "catalog_id": "aws-icons",
                        "entry_id": "service:storage:amazon-simple-storage-service",
                        "kind": "service",
                        "category": "storage",
                        "slug": "amazon-simple-storage-service"
                    }
                }
            },
            {
                "op": "add_edge",
                "edge": {
                    "id": "e_fn_s3",
                    "from": "fn_existing",
                    "to": "s3_audit",
                    "label": "Write audit log",
                    "direction": "one_way"
                }
            }
        ]
    })
    .to_string()
}

fn rebuild_page_patch_json() -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Rebuild clean serverless audit topology",
        "source": { "actor": "ai", "request_id": "req-rebuild" },
        "operations": [
            {
                "op": "add_container",
                "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" }
            },
            {
                "op": "add_container",
                "container": {
                    "id": "region_east",
                    "kind": "region",
                    "label": "US East",
                    "subtitle": "us-east-1",
                    "parent": "aws_cloud"
                }
            },
            {
                "op": "add_node",
                "node": {
                    "id": "fn_api",
                    "kind": "service",
                    "label": "API Lambda",
                    "parent": "region_east",
                    "catalog_ref": {
                        "catalog_id": "aws-icons",
                        "entry_id": "service:compute:aws-lambda",
                        "kind": "service",
                        "category": "compute",
                        "slug": "aws-lambda"
                    }
                }
            },
            {
                "op": "add_node",
                "node": {
                    "id": "s3_audit",
                    "kind": "service",
                    "label": "Audit Bucket",
                    "parent": "region_east",
                    "catalog_ref": {
                        "catalog_id": "aws-icons",
                        "entry_id": "service:storage:amazon-simple-storage-service",
                        "kind": "service",
                        "category": "storage",
                        "slug": "amazon-simple-storage-service"
                    }
                }
            },
            {
                "op": "add_edge",
                "edge": {
                    "id": "e_api_s3",
                    "from": "fn_api",
                    "to": "s3_audit",
                    "label": "Write audit log",
                    "direction": "one_way"
                }
            }
        ]
    })
    .to_string()
}

fn patch_request(
    prompt: String,
    heal_config: SemanticHealConfig,
    history_context: Vec<ChatHistoryTurn>,
    request_id: &str,
) -> PatchTopologyRequest {
    PatchTopologyRequest {
        page_id: "page_main".to_string(),
        user_prompt: prompt,
        selection: AiSelection::default(),
        request_id: request_id.to_string(),
        actor: ApprovalActor::WebUser,
        now_epoch_secs: 1_700_000_000,
        ttl_secs: 600,
        heal_config,
        layout_options: LayoutOptions::default(),
        history_context,
    }
}

#[test]
fn patch_topology_long_spec_default_budget_survives_36066_tokens_and_succeeds_round3() -> TestResult
{
    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let doc = non_empty_aws_doc()?;

    let long_prompt = build_long_spec_prompt();
    assert_eq!(analyze_spec(&long_prompt)?.tier, SpecTier::Long);

    let failed_usage = TokenUsage {
        input_tokens: Some(12_000),
        output_tokens: Some(6_033),
        total_tokens: Some(18_033),
    };
    let pass_usage = TokenUsage {
        input_tokens: Some(3_000),
        output_tokens: Some(1_000),
        total_tokens: Some(4_000),
    };
    let provider = ScriptedPatchProvider::new(vec![
        (empty_ops_patch_json(), failed_usage.clone()),
        (empty_ops_patch_json(), failed_usage),
        (add_s3_patch_json(), pass_usage),
    ]);

    let cfg = SemanticHealConfig::default();
    assert_eq!(cfg.egress_policy.max_total_tokens, 32_768);
    let req = patch_request(long_prompt, cfg, Vec::new(), "req-patch-long-r3");

    let preview = poll_ready(svc.patch_topology_with_progress(
        &provider,
        &doc,
        &req,
        &NeverCancelled,
        &NoopProgressSink,
    ))??;

    assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(preview.rounds_used, 3);
    assert_eq!(preview.traces.len(), 3);
    assert_eq!(
        preview.traces[0].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(
        preview.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(preview.traces[2].outcome, HealRoundOutcome::Passed);
    assert_eq!(preview.traces[0].usage.total_tokens, Some(18_033));
    assert_eq!(preview.traces[1].usage.total_tokens, Some(18_033));
    assert_eq!(provider.captured_prompts().len(), 3);
    assert!(preview.proposed_document.is_some());
    assert!(preview.layout_preview.is_some());
    Ok(())
}

#[test]
fn patch_topology_emptied_page_skips_stale_history_on_long_spec_and_preserves_otherwise(
) -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let non_empty_doc = non_empty_aws_doc()?;

    let mut emptied_doc = non_empty_doc.clone();
    emptied_doc.document_revision = 4;
    emptied_doc.pages[0].topology = Default::default();
    let emptied_doc = canonicalize_document(&emptied_doc);

    let stale_history = vec![
        ChatHistoryTurn {
            role: "user".to_string(),
            content: "STALE_DELETED_ARCH_EKS_CLUSTER".to_string(),
        },
        ChatHistoryTurn {
            role: "assistant".to_string(),
            content: "Created legacy EKS topology".to_string(),
        },
    ];
    let long_prompt = build_long_spec_prompt();
    assert_eq!(analyze_spec(&long_prompt)?.tier, SpecTier::Long);

    let ok_usage = TokenUsage {
        input_tokens: Some(1_000),
        output_tokens: Some(500),
        total_tokens: Some(1_500),
    };

    // 1. Emptied page + Long spec: skips stale conversation history and rebuilds cleanly.
    let emptied_long_provider =
        ScriptedPatchProvider::new(vec![(rebuild_page_patch_json(), ok_usage.clone())]);
    let rebuilt = poll_ready(svc.patch_topology_with_progress(
        &emptied_long_provider,
        &emptied_doc,
        &patch_request(
            long_prompt.clone(),
            SemanticHealConfig::default(),
            stale_history.clone(),
            "req-emptied-long",
        ),
        &NeverCancelled,
        &NoopProgressSink,
    ))??;
    assert_eq!(rebuilt.status, SemanticHealStatus::ReadyForApproval);
    assert!(rebuilt.layout_preview.is_some());
    let rebuilt_doc = rebuilt
        .proposed_document
        .as_ref()
        .ok_or("missing rebuilt proposed_document")?;
    assert_eq!(rebuilt_doc.pages[0].topology.containers.len(), 2);
    assert_eq!(rebuilt_doc.pages[0].topology.nodes.len(), 2);
    assert_eq!(rebuilt_doc.pages[0].topology.edges.len(), 1);
    let emptied_long_prompts = emptied_long_provider.captured_prompts();
    assert_eq!(emptied_long_prompts.len(), 1);
    assert!(!emptied_long_prompts[0].contains("RECENT CONVERSATION CONTEXT:"));
    assert!(!emptied_long_prompts[0].contains("STALE_DELETED_ARCH_EKS_CLUSTER"));
    assert!(emptied_long_prompts[0].contains("Provision a serverless AWS audit workflow"));

    // 2. Non-empty page + Long spec: preserves RECENT CONVERSATION CONTEXT.
    let non_empty_long_provider =
        ScriptedPatchProvider::new(vec![(add_s3_patch_json(), ok_usage.clone())]);
    let patched = poll_ready(svc.patch_topology_with_progress(
        &non_empty_long_provider,
        &non_empty_doc,
        &patch_request(
            long_prompt,
            SemanticHealConfig::default(),
            stale_history.clone(),
            "req-non-empty-long",
        ),
        &NeverCancelled,
        &NoopProgressSink,
    ))??;
    assert_eq!(patched.status, SemanticHealStatus::ReadyForApproval);
    let non_empty_prompts = non_empty_long_provider.captured_prompts();
    assert_eq!(non_empty_prompts.len(), 1);
    assert!(non_empty_prompts[0].contains("RECENT CONVERSATION CONTEXT:"));
    assert!(non_empty_prompts[0].contains("STALE_DELETED_ARCH_EKS_CLUSTER"));

    // 3. Emptied page + short Standard prompt: preserves RECENT CONVERSATION CONTEXT.
    let short_prompt = "Rebuild an AWS Lambda function with S3 audit bucket in us-east-1";
    assert_eq!(analyze_spec(short_prompt)?.tier, SpecTier::Standard);
    let emptied_std_provider =
        ScriptedPatchProvider::new(vec![(rebuild_page_patch_json(), ok_usage)]);
    let rebuilt_std = poll_ready(svc.patch_topology_with_progress(
        &emptied_std_provider,
        &emptied_doc,
        &patch_request(
            short_prompt.to_string(),
            SemanticHealConfig::default(),
            stale_history,
            "req-emptied-std",
        ),
        &NeverCancelled,
        &NoopProgressSink,
    ))??;
    assert_eq!(rebuilt_std.status, SemanticHealStatus::ReadyForApproval);
    let emptied_std_prompts = emptied_std_provider.captured_prompts();
    assert_eq!(emptied_std_prompts.len(), 1);
    assert!(emptied_std_prompts[0].contains("RECENT CONVERSATION CONTEXT:"));
    assert!(emptied_std_prompts[0].contains("STALE_DELETED_ARCH_EKS_CLUSTER"));
    Ok(())
}

#[test]
fn patch_topology_explicit_tight_budget_fails_with_budget_exceeded_and_prior_reason() -> TestResult
{
    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let doc = non_empty_aws_doc()?;

    let long_prompt = build_long_spec_prompt();
    assert_eq!(analyze_spec(&long_prompt)?.tier, SpecTier::Long);

    let provider = ScriptedPatchProvider::new(vec![
        (
            empty_ops_patch_json(),
            TokenUsage {
                input_tokens: Some(1_000),
                output_tokens: Some(600),
                total_tokens: Some(1_600),
            },
        ),
        (
            add_s3_patch_json(),
            TokenUsage {
                input_tokens: Some(500),
                output_tokens: Some(200),
                total_tokens: Some(700),
            },
        ),
    ]);

    let tight_cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        egress_policy: AiEgressPolicy {
            max_total_tokens: 1_500,
            ..Default::default()
        },
        ..Default::default()
    };

    let res = poll_ready(svc.patch_topology_with_progress(
        &provider,
        &doc,
        &patch_request(long_prompt, tight_cfg, Vec::new(), "req-tight-budget"),
        &NeverCancelled,
        &NoopProgressSink,
    ))?;

    let Err(err) = res else {
        return Err("expected explicit tight token budget to fail with AI_BUDGET_EXCEEDED".into());
    };
    assert_eq!(err.error_code(), "AI_BUDGET_EXCEEDED");
    let msg = err.to_string();
    assert!(
        msg.contains("cumulative AI token budget exhausted"),
        "expected budget exhaustion prefix in error message, got: {msg}"
    );
    assert!(
        msg.contains("AI_EMPTY_TOPOLOGY_PATCH") && msg.contains("empty no-op TopologyPatch"),
        "expected prior round failure reason in error message, got: {msg}"
    );
    assert_eq!(provider.captured_prompts().len(), 1);
    Ok(())
}

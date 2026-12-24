use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

use p2a_ai::{NoopProgressSink, SemanticHealConfig};
use p2a_application::ResolvedAiProvider;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, BoxFuture, CancellationCheck, NetworkState, PortError, ReasoningEffort,
    TokenUsage,
};
use p2a_schema::{parse_yaml, AiSelection, ArchitectureDocument};

use super::ask::{build_ask_request, AskArgs};
use super::generate_edit::{build_edit_request, build_generate_request, GenerateArgs};
use super::long_spec::{CommonAiArgs, SpecModeArg};
use crate::cli_types::GlobalCliArgs;
use crate::commands::output::run_cancellable_async;
use crate::composition_builders::{
    build_compute_runtime, build_writable_runtime, CliDbState, CliReadAccess,
    CliWorkspaceReadAccess,
};

const GOLDEN_AWS: &str =
    include_str!("../../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[derive(Default)]
struct CapturingAiProvider {
    seen: Mutex<Vec<AiCompletionRequest>>,
    delay_ms: u64,
    reply_content: String,
    auto_wire_patch: bool,
}

impl CapturingAiProvider {
    fn for_json(content: &str) -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
            delay_ms: 0,
            reply_content: content.to_string(),
            auto_wire_patch: false,
        }
    }

    fn for_wire_patch() -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
            delay_ms: 0,
            reply_content: String::new(),
            auto_wire_patch: true,
        }
    }

    fn last_request(&self) -> Option<AiCompletionRequest> {
        self.seen.lock().ok().and_then(|g| g.last().cloned())
    }
}

fn build_wire_patch_reply(request: &AiCompletionRequest) -> String {
    let wire_json = request
        .user_prompt
        .split_once("WIRE CONTEXT (JSON):\n")
        .map(|(_, rhs)| rhs)
        .unwrap_or("{}");
    let wire: serde_json::Value = serde_json::from_str(wire_json).unwrap_or_default();
    let page_id = wire
        .get("page_id")
        .and_then(|v| v.as_str())
        .unwrap_or("page_main");
    let base_fp = wire
        .get("base_topology_fingerprint")
        .and_then(|v| v.as_str())
        .unwrap_or("sha256:0");
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": base_fp,
        "summary": "Captured mock addition",
        "source": {
            "actor": "ai",
            "provider": "mock",
            "request_id": request.request_id
        },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "mock_lambda_api",
                "kind": "service",
                "label": "AWS Lambda Handler",
                "catalog_ref": {
                    "catalog_id": p2a_schema::AWS_CATALOG_ID,
                    "entry_id": "service:compute:aws-lambda",
                    "kind": "service",
                    "category": "compute",
                    "slug": "aws-lambda"
                }
            }
        }]
    })
    .to_string()
}

impl AiProviderPort for CapturingAiProvider {
    fn provider_id(&self) -> &str {
        "capturing-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "capturing-mock".to_string(),
            model_id: "default-cap-model".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 32_768,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if hooks.require_streaming {
                return Err(PortError::not_supported("streaming unsupported"));
            }
            if let Ok(mut g) = self.seen.lock() {
                g.push(request.clone());
            }
            if self.delay_ms > 0 {
                std::future::pending::<()>().await;
                if cancel.is_cancelled() {
                    return Err(PortError::cancelled());
                }
            }
            let content = if self.auto_wire_patch {
                build_wire_patch_reply(&request)
            } else {
                self.reply_content.clone()
            };
            Ok(AiCompletionResponse {
                provider_id: "capturing-mock".to_string(),
                model_id: request
                    .model
                    .unwrap_or_else(|| "default-cap-model".to_string()),
                request_id: request.request_id,
                content,
                usage: TokenUsage::default(),
            })
        })
    }
}

fn default_common_ai() -> CommonAiArgs {
    CommonAiArgs {
        profile: None,
        provider: None,
        model: None,
        ollama_endpoint: None,
        base_url: None,
        region: None,
        reasoning_effort: None,
        max_output_tokens: None,
        image: None,
        max_heal: 1,
        yes: true,
        dry_run: true,
        json_report: true,
    }
}

fn sample_doc() -> ArchitectureDocument {
    parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

#[test]
fn c1_1_generate_and_edit_propagate_profile_tokens_model_and_title() {
    let provider = Arc::new(CapturingAiProvider::for_wire_patch());
    let resolved = ResolvedAiProvider {
        provider: Arc::clone(&provider) as Arc<dyn AiProviderPort>,
        effective_model: Some("gpt-4.1-profile".to_string()),
        reasoning_effort: Some(ReasoningEffort::Low),
        max_output_tokens: Some(12_000),
    };

    let gen_args = GenerateArgs {
        prompt: Some("Build an API".to_string()),
        prompt_file: None,
        title: "Custom CLI Title".to_string(),
        spec_mode: SpecModeArg::Standard,
        max_pages: None,
        deadline_ms: None,
        out: None,
        save_doc: None,
        common: default_common_ai(),
    };
    let gen_req = build_generate_request(
        &gen_args,
        "Build an API".to_string(),
        "sha256:00".to_string(),
        Vec::new(),
        &resolved,
        1_700_000_000,
    );
    assert_eq!(gen_req.document_title, "Custom CLI Title");
    assert_eq!(
        gen_req.heal_config.model.as_deref(),
        Some("gpt-4.1-profile")
    );
    assert_eq!(gen_req.heal_config.max_output_tokens, 12_000);

    let edit_req = build_edit_request(
        "page_main".to_string(),
        "Add API".to_string(),
        AiSelection::default(),
        &default_common_ai(),
        Vec::new(),
        &resolved,
        1_700_000_000,
    );
    assert_eq!(
        edit_req.heal_config.model.as_deref(),
        Some("gpt-4.1-profile")
    );
    assert_eq!(edit_req.heal_config.max_output_tokens, 12_000);

    let default_resolved = ResolvedAiProvider {
        provider: Arc::clone(&provider) as Arc<dyn AiProviderPort>,
        effective_model: None,
        reasoning_effort: None,
        max_output_tokens: None,
    };
    let mut blank_title_args = gen_args;
    blank_title_args.title = "   ".to_string();
    let default_gen = build_generate_request(
        &blank_title_args,
        "Build an API".to_string(),
        "sha256:00".to_string(),
        Vec::new(),
        &default_resolved,
        1_700_000_000,
    );
    assert_eq!(default_gen.document_title, "Generated AWS Architecture");
    assert_eq!(
        default_gen.heal_config.max_output_tokens,
        SemanticHealConfig::default().max_output_tokens
    );

    let rt = build_compute_runtime(&GlobalCliArgs::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let tokio_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let gen_preview = tokio_rt
        .block_on(rt.read_services().generate_topology_with_progress(
            resolved.provider.as_ref(),
            &gen_req,
            &p2a_ports::NeverCancelled,
            &NoopProgressSink,
        ))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        gen_preview
            .proposed_document
            .as_ref()
            .map(|d| d.meta.title.as_str()),
        Some("Custom CLI Title")
    );
    let captured = provider.last_request().unwrap_or_else(|| unreachable!());
    assert_eq!(captured.model.as_deref(), Some("gpt-4.1-profile"));
    assert_eq!(captured.max_output_tokens, 12_000);
}

#[test]
fn c1_1_ask_precedence_profile_override_default_and_16k_cap() {
    let provider = Arc::new(CapturingAiProvider::for_json("Markdown answer."));
    let doc = sample_doc();
    let rt = build_compute_runtime(&GlobalCliArgs::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let tokio_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let mk_args = |override_tok: Option<u32>| AskArgs {
        first: None,
        second: None,
        doc: None,
        prompt_file: None,
        page: None,
        select: None,
        profile: None,
        provider: None,
        model: None,
        ollama_endpoint: None,
        base_url: None,
        region: None,
        reasoning_effort: None,
        image: None,
        max_output_tokens: override_tok,
        deadline_ms: None,
        json: true,
    };

    for (explicit_tok, profile_tok, expected_tok) in [
        (None, None, 2048),
        (None, Some(9_000), 9_000),
        (Some(4_096), Some(9_000), 4_096),
        (None, Some(32_768), 16_384),
    ] {
        let resolved = ResolvedAiProvider {
            provider: Arc::clone(&provider) as Arc<dyn AiProviderPort>,
            effective_model: Some("ask-model".to_string()),
            reasoning_effort: None,
            max_output_tokens: profile_tok,
        };
        let req = build_ask_request(
            &doc,
            &mk_args(explicit_tok),
            "Explain VPC".to_string(),
            &resolved,
            1_700_000_000,
        );
        assert_eq!(req.max_output_tokens, expected_tok);
        let resp = tokio_rt
            .block_on(rt.read_services().ask_architecture_question_with_progress(
                resolved.provider.as_ref(),
                &doc,
                &req,
                &p2a_ports::NeverCancelled,
                &NoopProgressSink,
                None,
            ))
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(resp.answer_markdown, "Markdown answer.");
        let captured = provider.last_request().unwrap_or_else(|| unreachable!());
        assert_eq!(captured.max_output_tokens, expected_tok);
        assert_eq!(captured.model.as_deref(), Some("ask-model"));
    }
}

#[test]
fn c1_2_distill_deadline_exceeded_exits_130() {
    let provider = Arc::new(CapturingAiProvider {
        seen: Mutex::new(Vec::new()),
        delay_ms: 400,
        reply_content: "## System Goal & Scope\nSlow reply.".to_string(),
        auto_wire_patch: false,
    });
    let rt = build_compute_runtime(&GlobalCliArgs::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let tokio_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let req = p2a_application::DistillSpecRequest {
        prompt: "Build API Gateway + Lambda".to_string(),
        request_id: "distill-timeout".to_string(),
        actor: p2a_ports::ApprovalActor::CliUser,
        model_profile_id: None,
        provider: None,
        model: None,
        max_output_tokens: 2048,
    };
    let err = run_cancellable_async(&tokio_rt, Some(25), |cancel| {
        let rt_ref = &rt;
        let provider_ref = provider.as_ref();
        let req_ref = &req;
        async move {
            let c: &dyn CancellationCheck = cancel.as_ref();
            rt_ref
                .read_services()
                .distill_spec_with_progress(provider_ref, req_ref, c, &NoopProgressSink)
                .await
        }
    })
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(err.code, 130);
    assert!(err.message.contains("DEADLINE_EXCEEDED"));
}

#[test]
fn c1_5_workspace_write_runtime_reports_current_db_version_8() {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let ws = std::env::temp_dir().join(format!("p2a_cli_c15_{}_{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ws);
    let global = GlobalCliArgs {
        workspace: Some(ws.clone()),
        ..Default::default()
    };
    let runtime = build_writable_runtime(&global)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        runtime.db_state(),
        &CliDbState::Ready {
            version: p2a_infrastructure::CURRENT_DB_MIGRATION_VERSION
        }
    );
    assert_eq!(p2a_infrastructure::CURRENT_DB_MIGRATION_VERSION, 9);
    drop(runtime);
    let _ = std::fs::remove_dir_all(&ws);
}

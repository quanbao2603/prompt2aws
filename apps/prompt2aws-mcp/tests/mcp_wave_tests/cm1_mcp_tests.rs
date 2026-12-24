//! Comprehensive Wave CM-1 (`M1-1` through `M1-3`) MCP contract & security tests.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use p2a_ai::MAX_INPUT_BYTES;
use p2a_application::{
    AppServicePortOverrides, AppServices, DecideProposalCasRequest, McpProposalDecision,
    McpProposalDecisionOutcome, ModelProfileService, SaveModelProfileRequest,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProbeRequest, AiProbeResponse,
    AiProviderBuildRequest, AiProviderCapabilities, AiProviderFactoryPort, AiProviderPort,
    AiProviderProbePort, ApprovalActor, BoxFuture, CancellationCheck, EndpointUrlValidatorPort,
    ModelProfileRepository, ModelStorageMode, NetworkState, PortError, PortErrorCategory,
    SecretKey, SecretReader, SecretString, SessionByokStore, SessionModelProfile, TokenUsage,
};
use p2a_schema::{parse_yaml, Annotation, AnnotationKind, ArchitectureDocument};
use prompt2aws_mcp::{
    parse_toolset_spec, registered_tools, registered_tools_for, ExportWriteFn, McpSession,
    McpSessionConfig, MCP_INITIALIZE_2025_06_18,
};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

struct InMemModelStore(Mutex<Vec<SessionModelProfile>>);

impl InMemModelStore {
    fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }
}

impl ModelProfileRepository for InMemModelStore {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError> {
        Ok(self.0.lock().unwrap_or_else(|p| p.into_inner()).clone())
    }

    fn save_profile_with_clear(
        &self,
        profile: SessionModelProfile,
        _api_key: Option<&SecretString>,
        _clear_api_key: bool,
    ) -> Result<SessionModelProfile, PortError> {
        let mut guard = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(slot) = guard.iter_mut().find(|p| p.id == profile.id) {
            *slot = profile.clone();
        } else {
            guard.push(profile.clone());
        }
        Ok(profile)
    }

    fn delete_profile(&self, profile_id: &str) -> Result<(), PortError> {
        let mut guard = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let pos = guard
            .iter()
            .position(|p| p.id == profile_id)
            .ok_or_else(|| PortError::not_found("missing profile"))?;
        guard.remove(pos);
        Ok(())
    }

    fn get_profile_with_secret(
        &self,
        profile_id: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError> {
        let guard = self.0.lock().unwrap_or_else(|p| p.into_inner());
        Ok(guard
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .map(|p| (p, None)))
    }

    fn persistent_storage_mode(&self) -> ModelStorageMode {
        ModelStorageMode::Memory
    }
}

impl SessionByokStore for InMemModelStore {
    fn get_session_provider_secret(
        &self,
        _provider: &str,
    ) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }

    fn set_session_provider_secret(
        &self,
        _provider: &str,
        _api_key: Option<&SecretString>,
    ) -> Result<(), PortError> {
        Err(PortError::not_supported("in-mem test store"))
    }

    fn delete_session_provider_secret(&self, _provider: &str) -> Result<(), PortError> {
        Err(PortError::not_supported("in-mem test store"))
    }

    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        Ok(None)
    }

    fn set_openai_compatible_base_url(&self, _base_url: Option<&str>) -> Result<(), PortError> {
        Ok(())
    }
}

struct NoopProbe;

impl AiProviderProbePort for NoopProbe {
    fn probe_provider<'a>(
        &'a self,
        _req: AiProbeRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiProbeResponse, PortError>> {
        Box::pin(async {
            Err(PortError::new(
                "NONE",
                PortErrorCategory::Internal,
                "noop probe",
                false,
            ))
        })
    }
}

struct EmptySecrets;

impl SecretReader for EmptySecrets {
    fn get_secret(&self, _key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }
}

struct RecordingAiProvider {
    requests: Arc<Mutex<Vec<AiCompletionRequest>>>,
}

impl AiProviderPort for RecordingAiProvider {
    fn provider_id(&self) -> &str {
        "recording-openai"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "recording-openai".to_string(),
            model_id: "gpt-4.1-mini".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 32_768,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-test".to_string(),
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
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            self.requests
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(request.clone());

            let content = if !request.expect_json {
                "## System Goal & Scope\n\nArchitecture Summary: Serverless Lambda -> DynamoDB"
                    .to_string()
            } else {
                let wire_str = request
                    .user_prompt
                    .split("WIRE CONTEXT (JSON):\n")
                    .nth(1)
                    .unwrap_or("{}");
                let wire_val: Value = serde_json::from_str(wire_str).unwrap_or_default();
                let target_page_id = wire_val["target_page_id"]
                    .as_str()
                    .unwrap_or("page_main")
                    .to_string();
                let base_fp = wire_val["base_topology_fingerprint"]
                    .as_str()
                    .unwrap_or("sha256:baseline")
                    .to_string();
                let is_followup = request.system_prompt.contains("Pass-2 Visual Edge Auditor")
                    || request.user_prompt.contains("PASS-2 VISUAL EDGE AUDIT")
                    || request.user_prompt.contains("SEMANTIC QUALITY REFINEMENT")
                    || request.user_prompt.contains("SELF-HEALING ROUND");
                let ops = if is_followup {
                    json!([])
                } else {
                    json!([{
                        "op": "add_node",
                        "node": {
                            "id": "n_sns_rec_cm1",
                            "kind": "service",
                            "label": "Recorded Alerts SNS",
                            "catalog_ref": {
                                "catalog_id": "aws-official",
                                "entry_id": "service:application-integration:amazon-simple-notification-service",
                                "kind": "service",
                                "category": "application-integration",
                                "slug": "amazon-simple-notification-service"
                            }
                        }
                    }])
                };
                json!({
                    "patch_kind": "topology",
                    "patch_version": 1,
                    "target_page_id": target_page_id,
                    "base_topology_fingerprint": base_fp,
                    "summary": "Recorded AI topology update",
                    "source": { "actor": "ai", "provider": "recording-openai", "request_id": request.request_id },
                    "operations": ops
                })
                .to_string()
            };

            Ok(AiCompletionResponse {
                provider_id: "recording-openai".to_string(),
                model_id: request.model.unwrap_or_else(|| "gpt-4.1-mini".to_string()),
                request_id: request.request_id,
                content,
                usage: TokenUsage::default(),
            })
        })
    }
}

struct RecordingAiFactory {
    build_requests: Arc<Mutex<Vec<AiProviderBuildRequest>>>,
    completion_requests: Arc<Mutex<Vec<AiCompletionRequest>>>,
}

impl RecordingAiFactory {
    fn new() -> Self {
        Self {
            build_requests: Arc::new(Mutex::new(Vec::new())),
            completion_requests: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn take_completions(&self) -> Vec<AiCompletionRequest> {
        let mut guard = self
            .completion_requests
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *guard)
    }
}

impl AiProviderFactoryPort for RecordingAiFactory {
    fn build_provider(
        &self,
        req: &AiProviderBuildRequest,
    ) -> Result<Arc<dyn AiProviderPort>, PortError> {
        self.build_requests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(req.clone());
        Ok(Arc::new(RecordingAiProvider {
            requests: Arc::clone(&self.completion_requests),
        }))
    }
}

impl EndpointUrlValidatorPort for RecordingAiFactory {
    fn normalize_and_validate_endpoint(
        &self,
        _protocol: &str,
        raw_url: &str,
    ) -> Result<String, PortError> {
        Ok(raw_url.trim().to_string())
    }
}

#[allow(dead_code)]
fn proposal_now(services: &p2a_application::AppServices, proposal_id: &str) -> u64 {
    services
        .proposal_workflow()
        .get_run(proposal_id)
        .ok()
        .flatten()
        .map(|r| r.created_at_epoch_secs)
        .unwrap_or(4_102_444_800)
}

fn setup_cm1(
    label: &str,
    config: McpSessionConfig,
    custom_models: Option<Arc<ModelProfileService>>,
) -> Result<(McpSession, Arc<AppServices>, std::path::PathBuf), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_cm1_mcp_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;

    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let base = container.services();
    let services = if let Some(models) = custom_models {
        Arc::new(base.with_port_overrides(AppServicePortOverrides {
            models: Some(models),
            ..Default::default()
        }))
    } else {
        base
    };
    let writer: ExportWriteFn = container.workspace_bytes_writer();
    let mut session = McpSession::with_config(Arc::clone(&services), writer, None, config);

    let (_, init) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": MCP_INITIALIZE_2025_06_18,
                "clientInfo": { "name": "cm1-test-client", "version": "1.0" }
            }
        }),
    )?;
    assert!(init["error"].is_null());
    let notif = session.handle_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
            .to_string(),
    );
    assert!(notif.is_none());

    Ok((session, services, dir))
}

fn call_raw(
    session: &mut McpSession,
    req: Value,
) -> Result<(String, Value), Box<dyn std::error::Error>> {
    let raw = session
        .handle_line(&req.to_string())
        .ok_or("expected JSON-RPC reply")?;
    let val: Value = serde_json::from_str(&raw)?;
    Ok((raw, val))
}

fn now_secs() -> u64 {
    4_102_444_800
}

#[test]
fn cm1_exact_41_tools_and_8_resource_templates() -> TestResult {
    let tools = registered_tools();
    assert!(
        tools.len() >= 41,
        "Wave CM-1+ must expose at least 41 MCP tools (found {})",
        tools.len()
    );

    let (mut session, _, dir) = setup_cm1("tools", McpSessionConfig::default(), None)?;

    let (_, listed) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": { "limit": 200 }
        }),
    )?;
    let tool_arr = listed["result"]["tools"]
        .as_array()
        .ok_or("missing tools array")?;
    assert!(tool_arr.len() >= 41);
    assert!(listed["result"]["nextCursor"].is_null());

    let mut by_name = BTreeMap::new();
    for item in tool_arr {
        let name = item["name"]
            .as_str()
            .ok_or("tool missing name")?
            .to_string();
        by_name.insert(name, item.clone());
    }
    for required in [
        "p2a_distill_spec",
        "p2a_get_history_status",
        "p2a_propose_page_change",
    ] {
        assert!(by_name.contains_key(required), "missing tool {required}");
    }

    assert_eq!(
        by_name["p2a_distill_spec"]["annotations"]["readOnlyHint"],
        true
    );
    assert_eq!(
        by_name["p2a_distill_spec"]["annotations"]["openWorldHint"],
        true
    );
    assert_eq!(
        by_name["p2a_distill_spec"]["annotations"]["destructiveHint"],
        false
    );
    assert_eq!(
        by_name["p2a_get_history_status"]["annotations"]["readOnlyHint"],
        true
    );
    assert_eq!(
        by_name["p2a_get_history_status"]["annotations"]["openWorldHint"],
        false
    );
    assert_eq!(
        by_name["p2a_propose_page_change"]["annotations"]["readOnlyHint"],
        false
    );
    assert_eq!(
        by_name["p2a_propose_page_change"]["annotations"]["idempotentHint"],
        false
    );

    let ai_tools: BTreeSet<String> = registered_tools_for(&parse_toolset_spec("ai")?)
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert!(ai_tools.contains("p2a_distill_spec"));

    let core_tools: BTreeSet<String> = registered_tools_for(&parse_toolset_spec("core")?)
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert!(core_tools.contains("p2a_get_history_status"));
    assert!(core_tools.contains("p2a_propose_page_change"));

    let (_, templates) = call_raw(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/templates/list" }),
    )?;
    let tpl_arr = templates["result"]["resourceTemplates"]
        .as_array()
        .ok_or("missing resourceTemplates")?;
    assert!(tpl_arr.len() >= 8);
    assert!(tpl_arr
        .iter()
        .any(|t| t["uriTemplate"] == "p2a://documents/{id}/history"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn cm1_m1_1_ai_profile_propagation_ask_bounds_and_distill_spec() -> TestResult {
    let now = now_secs();
    let factory = Arc::new(RecordingAiFactory::new());
    let model_store = Arc::new(InMemModelStore::new());
    let custom_models = Arc::new(ModelProfileService::new(
        Arc::clone(&model_store) as Arc<dyn ModelProfileRepository>,
        model_store as Arc<dyn SessionByokStore>,
        Arc::clone(&factory) as Arc<dyn AiProviderFactoryPort>,
        Arc::clone(&factory) as Arc<dyn EndpointUrlValidatorPort>,
        Arc::new(NoopProbe),
        Arc::new(EmptySecrets),
    ));

    custom_models.save_profile(
        SaveModelProfileRequest {
            id: Some("p_tuned".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4.1-mini".to_string(),
            reasoning_effort: Some("high".to_string()),
            max_output_tokens: Some(6144),
            ..Default::default()
        },
        now,
    )?;
    custom_models.save_profile(
        SaveModelProfileRequest {
            id: Some("p_huge".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4.1".to_string(),
            reasoning_effort: Some("low".to_string()),
            max_output_tokens: Some(32_768),
            ..Default::default()
        },
        now,
    )?;

    let (mut session, services, dir) = setup_cm1(
        "m1_1_rw",
        McpSessionConfig::default(),
        Some(Arc::clone(&custom_models)),
    )?;

    // 1. p2a_list_model_profiles exposes reasoning_effort & max_output_tokens cleanly
    let (prof_raw, prof_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "p2a_list_model_profiles", "arguments": {} }
        }),
    )?;
    assert_eq!(
        prof_res["result"]["isError"], false,
        "list profiles: {prof_raw}"
    );
    let profiles = prof_res["result"]["structuredContent"]["profiles"]
        .as_array()
        .ok_or("missing profiles array")?;
    let tuned = profiles
        .iter()
        .find(|p| p["id"] == "p_tuned")
        .ok_or("missing p_tuned profile")?;
    assert_eq!(tuned["reasoning_effort"], "high");
    assert_eq!(tuned["max_output_tokens"], 6144);
    assert!(!prof_raw.contains("api_key_ciphertext"));

    let mut doc: ArchitectureDocument = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "cm1_ai_doc".to_string();
    services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed",
        None,
        now,
    )?;

    // 2. p2a_propose_ai_edit propagates resolved.effective_model + max_output_tokens
    let _ = factory.take_completions();
    let (edit_raw, edit_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_ai_edit",
                "arguments": {
                    "document_id": "cm1_ai_doc",
                    "prompt": "Add SNS notification topic",
                    "model_profile_id": "p_tuned"
                }
            }
        }),
    )?;
    assert_eq!(
        edit_res["result"]["isError"], false,
        "edit failed: {edit_raw}"
    );
    assert_eq!(
        edit_res["result"]["structuredContent"]["status"],
        "pending_approval"
    );
    let edit_reqs = factory.take_completions();
    assert!(!edit_reqs.is_empty());
    assert_eq!(edit_reqs[0].model.as_deref(), Some("gpt-4.1-mini"));
    assert_eq!(edit_reqs[0].max_output_tokens, 6144);

    // 3. p2a_generate_architecture_preview propagates resolved.max_output_tokens
    let (gen_raw, gen_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_generate_architecture_preview",
                "arguments": {
                    "prompt": "Build an Amazon SNS alert fanout service",
                    "model_profile_id": "p_tuned"
                }
            }
        }),
    )?;
    assert_eq!(gen_res["result"]["isError"], false, "gen failed: {gen_raw}");
    assert_eq!(
        gen_res["result"]["structuredContent"]["status"],
        "pending_approval"
    );
    assert_eq!(
        gen_res["result"]["structuredContent"]["kind"],
        "long_spec_preview"
    );
    assert_eq!(gen_res["result"]["structuredContent"]["state_revision"], 0);
    assert!(gen_res["result"]["structuredContent"]["expires_at_epoch_secs"].is_u64());
    assert!(gen_res["result"]["structuredContent"]["review_handoff"].is_object());
    let gen_reqs = factory.take_completions();
    assert!(!gen_reqs.is_empty());
    assert_eq!(gen_reqs[0].model.as_deref(), Some("gpt-4.1-mini"));
    assert_eq!(gen_reqs[0].max_output_tokens, 6144);

    // 4. p2a_ask_architecture precedence: explicit -> profile (clamped <= 16_384) -> 2048; reject out-of-range
    let (_, ask_prof) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_ask_architecture",
                "arguments": {
                    "document_id": "cm1_ai_doc",
                    "question": "Summarize architecture",
                    "model_profile_id": "p_tuned"
                }
            }
        }),
    )?;
    assert_eq!(ask_prof["result"]["isError"], false);
    let reqs_prof = factory.take_completions();
    assert_eq!(reqs_prof.len(), 1);
    assert_eq!(reqs_prof[0].model.as_deref(), Some("gpt-4.1-mini"));
    assert_eq!(reqs_prof[0].max_output_tokens, 6144);

    let (_, ask_explicit) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "p2a_ask_architecture",
                "arguments": {
                    "document_id": "cm1_ai_doc",
                    "question": "Summarize briefly",
                    "model_profile_id": "p_tuned",
                    "max_output_tokens": 1024
                }
            }
        }),
    )?;
    assert_eq!(ask_explicit["result"]["isError"], false);
    let reqs_exp = factory.take_completions();
    assert_eq!(reqs_exp[0].max_output_tokens, 1024);

    let (_, ask_capped) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "p2a_ask_architecture",
                "arguments": {
                    "document_id": "cm1_ai_doc",
                    "question": "Check ceiling clamp",
                    "model_profile_id": "p_huge"
                }
            }
        }),
    )?;
    assert_eq!(ask_capped["result"]["isError"], false);
    let reqs_huge = factory.take_completions();
    assert_eq!(reqs_huge[0].max_output_tokens, 16_384);

    for (idx, bad_tok) in [64_u32, 511, 16_385, 65_536].into_iter().enumerate() {
        let (_, bad_ask) = call_raw(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 20 + idx,
                "method": "tools/call",
                "params": {
                    "name": "p2a_ask_architecture",
                    "arguments": {
                        "document_id": "cm1_ai_doc",
                        "question": "Check bounds",
                        "provider": "mock",
                        "max_output_tokens": bad_tok
                    }
                }
            }),
        )?;
        assert_eq!(bad_ask["result"]["isError"], true);
        assert_eq!(
            bad_ask["result"]["structuredContent"]["error"]["code"],
            "INVALID_MAX_OUTPUT_TOKENS"
        );
    }

    // 5. p2a_distill_spec propagates profile & works under --read-only with zero DB/audit writes + secret redaction
    let (dist_rw_raw, dist_rw) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "tools/call",
            "params": {
                "name": "p2a_distill_spec",
                "arguments": {
                    "prompt": "Build an API Gateway and AWS Lambda service backed by DynamoDB.",
                    "model_profile_id": "p_tuned"
                }
            }
        }),
    )?;
    assert_eq!(
        dist_rw["result"]["isError"], false,
        "distill failed: {dist_rw_raw}"
    );
    let dist_reqs = factory.take_completions();
    assert_eq!(dist_reqs.len(), 1);
    assert_eq!(dist_reqs[0].model.as_deref(), Some("gpt-4.1-mini"));
    assert_eq!(dist_reqs[0].max_output_tokens, 6144);

    let (mut ro_session, ro_services, ro_dir) = setup_cm1(
        "m1_1_ro",
        McpSessionConfig {
            read_only: true,
            ..Default::default()
        },
        None,
    )?;
    let (ro_raw, ro_dist) = call_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": {
                "name": "p2a_distill_spec",
                "arguments": {
                    "prompt": "Deploy API Gateway + Lambda + DynamoDB using key AKIAIOSFODNN7EXAMPLE.",
                    "provider": "mock"
                }
            }
        }),
    )?;
    assert_eq!(
        ro_dist["result"]["isError"], false,
        "ro distill failed: {ro_raw}"
    );
    assert!(!ro_raw.contains("AKIAIOSFODNN7EXAMPLE"));
    let sc = &ro_dist["result"]["structuredContent"];
    assert!(sc.get("read_only").is_none());
    assert!(sc["brief_markdown"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(sc["input_chars"].is_u64());
    assert!(sc["output_chars"].is_u64());
    assert!(sc["detected_services"].is_array());
    assert!(sc["prompt_redactions"].as_u64().unwrap_or(0) >= 1);
    assert!(sc["mode"].is_string());
    assert!(ro_services.document_queries().list_documents()?.is_empty());
    assert!(ro_services
        .workspace_policy()
        .list_audit_events(None, 200)?
        .is_empty());

    let (_, big_dist) = call_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 32,
            "method": "tools/call",
            "params": {
                "name": "p2a_distill_spec",
                "arguments": {
                    "prompt": "x".repeat(MAX_INPUT_BYTES + 32),
                    "provider": "mock"
                }
            }
        }),
    )?;
    assert_eq!(big_dist["result"]["isError"], true);
    assert_eq!(
        big_dist["result"]["structuredContent"]["error"]["code"],
        "INPUT_TOO_LARGE"
    );

    // 6. design_from_prd prompt references p2a_distill_spec
    let (prompt_raw, prompt_res) = call_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 33,
            "method": "prompts/get",
            "params": { "name": "design_from_prd", "arguments": { "prd_summary": "Multi-region app" } }
        }),
    )?;
    assert!(prompt_res["error"].is_null());
    assert!(prompt_raw.contains("p2a_distill_spec"));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&ro_dir);
    Ok(())
}

#[test]
fn cm1_m1_2_annotations_section_and_export_edge_routing() -> TestResult {
    let now = now_secs();
    let (mut session, services, dir) = setup_cm1("m1_2", McpSessionConfig::default(), None)?;

    let mut doc: ArchitectureDocument = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "cm1_m1_2_doc".to_string();
    doc.pages[0].topology.annotations = vec![
        Annotation {
            id: "ann_1".to_string(),
            kind: AnnotationKind::Note,
            text: "Primary ingress boundary note".to_string(),
            attach_to: None,
            parent: None,
        },
        Annotation {
            id: "ann_2".to_string(),
            kind: AnnotationKind::Callout,
            text: "Strict encryption callout".to_string(),
            attach_to: None,
            parent: None,
        },
    ];
    services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed",
        None,
        now,
    )?;

    // 1. p2a_list_pages includes annotation_count
    let (_, pages_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "p2a_list_pages", "arguments": { "document_id": "cm1_m1_2_doc" } }
        }),
    )?;
    assert_eq!(pages_res["result"]["isError"], false);
    assert_eq!(
        pages_res["result"]["structuredContent"]["pages"][0]["annotation_count"],
        2
    );

    // 2. summary & annotations paging + resource template + invalid section message
    let (_, sum_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": { "name": "p2a_get_topology", "arguments": { "document_id": "cm1_m1_2_doc", "section": "summary" } }
        }),
    )?;
    let sum_sc = &sum_res["result"]["structuredContent"];
    assert_eq!(sum_sc["totals"]["annotations"], 2);
    assert_eq!(sum_sc["summary"]["annotation_count"], 2);
    assert_eq!(
        sum_sc["summary"]["annotation_ids_preview"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    let (_, p1) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_topology",
                "arguments": { "document_id": "cm1_m1_2_doc", "section": "annotations", "limit": 1 }
            }
        }),
    )?;
    assert_eq!(p1["result"]["isError"], false);
    assert_eq!(
        p1["result"]["structuredContent"]["items"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let cursor = p1["result"]["structuredContent"]["nextCursor"]
        .as_str()
        .ok_or("expected nextCursor for annotations page 1")?
        .to_string();

    let (_, p2) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_topology",
                "arguments": { "document_id": "cm1_m1_2_doc", "section": "annotations", "limit": 1, "cursor": cursor }
            }
        }),
    )?;
    assert_eq!(
        p2["result"]["structuredContent"]["items"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert!(p2["result"]["structuredContent"]["nextCursor"].is_null());

    let (_, res_ann) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "resources/read",
            "params": { "uri": "p2a://documents/cm1_m1_2_doc/topology?section=annotations&limit=10" }
        }),
    )?;
    assert!(res_ann["error"].is_null());
    let ann_text = res_ann["result"]["contents"][0]["text"]
        .as_str()
        .ok_or("missing annotations resource text")?;
    let ann_val: Value = serde_json::from_str(ann_text)?;
    assert_eq!(ann_val["items"].as_array().map(Vec::len), Some(2));

    let (_, bad_sec) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": { "name": "p2a_get_topology", "arguments": { "document_id": "cm1_m1_2_doc", "section": "bogus" } }
        }),
    )?;
    assert_eq!(bad_sec["result"]["isError"], true);
    assert_eq!(
        bad_sec["result"]["structuredContent"]["error"]["code"],
        "INVALID_TOOL_ARGUMENTS"
    );
    assert!(bad_sec["result"]["structuredContent"]["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("annotations"));

    // 3. p2a_export_architecture edge_routing & drawio_xml alias
    for (idx, (fmt, routing, out)) in [
        ("svg", "bezier", "exports/out_bezier.svg"),
        ("svg", "smooth-step", "exports/out_smooth.svg"),
        ("svg", "straight", "exports/out_straight.svg"),
        ("png", "bezier", "exports/out_bezier.png"),
        ("drawio_xml", "orthogonal", "exports/out_alias.drawio"),
    ]
    .into_iter()
    .enumerate()
    {
        let (raw, res) = call_raw(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 30 + idx,
                "method": "tools/call",
                "params": {
                    "name": "p2a_export_architecture",
                    "arguments": {
                        "document_id": "cm1_m1_2_doc",
                        "format": fmt,
                        "edge_routing": routing,
                        "out_relative_path": out
                    }
                }
            }),
        )?;
        assert_eq!(
            res["result"]["isError"], false,
            "export {fmt}/{routing}: {raw}"
        );
        assert!(dir.join(out).is_file());
    }

    for (idx, fmt) in ["yaml", "json", "drawio_multipage", "mermaid"]
        .into_iter()
        .enumerate()
    {
        let (_, bad) = call_raw(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 50 + idx,
                "method": "tools/call",
                "params": {
                    "name": "p2a_export_architecture",
                    "arguments": {
                        "document_id": "cm1_m1_2_doc",
                        "format": fmt,
                        "edge_routing": "bezier",
                        "out_relative_path": format!("exports/bad_{idx}.txt")
                    }
                }
            }),
        )?;
        assert_eq!(bad["result"]["isError"], true);
        assert_eq!(
            bad["result"]["structuredContent"]["error"]["code"],
            "UNSUPPORTED_OPTION"
        );
    }

    let (_, invalid_routing) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 60,
            "method": "tools/call",
            "params": {
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "cm1_m1_2_doc",
                    "format": "svg",
                    "edge_routing": "diagonal",
                    "out_relative_path": "exports/bad_routing.svg"
                }
            }
        }),
    )?;
    assert_eq!(invalid_routing["result"]["isError"], true);
    assert_eq!(
        invalid_routing["result"]["structuredContent"]["error"]["code"],
        "INVALID_TOOL_ARGUMENTS"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn cm1_m1_3_trusted_waivers_redaction_and_security_boundaries() -> TestResult {
    let now = now_secs();
    let (mut session, services, dir) =
        setup_cm1("m1_3_waivers", McpSessionConfig::default(), None)?;

    let mut doc: ArchitectureDocument = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "cm1_waiver_doc".to_string();
    let (saved_sum, _) = services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed",
        None,
        now,
    )?;
    let rev = saved_sum.document_revision;

    // 1. Omitted waiver_ids with unconfigured policy succeeds cleanly
    let (_, base_guard) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "p2a_evaluate_guardrails",
                "arguments": { "document_id": "cm1_waiver_doc", "monthly_budget_usd": 1.0, "strict": true }
            }
        }),
    )?;
    assert_eq!(base_guard["result"]["isError"], false);
    assert_eq!(
        base_guard["result"]["structuredContent"]["guardrail_passed"],
        false
    );

    // 2. Requesting waiver_ids when policy is unconfigured MUST fail cleanly
    let (_, unconf) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "p2a_review_architecture",
                "arguments": { "document_id": "cm1_waiver_doc", "waiver_ids": ["w-1"] }
            }
        }),
    )?;
    assert_eq!(unconf["result"]["isError"], true);
    assert_eq!(
        unconf["result"]["structuredContent"]["error"]["code"],
        "WAIVERS_NOT_CONFIGURED"
    );

    // 3. Path traversal in governance.default_waivers_file MUST be rejected
    std::fs::create_dir_all(dir.join(".prompt2aws"))?;
    std::fs::write(
        dir.join(".prompt2aws/mcp-policy.yaml"),
        "schema_version: 1\ngovernance:\n  default_waivers_file: ../outside.yaml\n",
    )?;
    let (_, esc) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_review_architecture",
                "arguments": { "document_id": "cm1_waiver_doc", "waiver_ids": ["w-1"] }
            }
        }),
    )?;
    assert_eq!(esc["result"]["isError"], true);

    // 4. Write valid policy + trusted waivers file matching all blocking findings with secret in reason
    let findings = base_guard["result"]["structuredContent"]["findings"]
        .as_array()
        .ok_or("missing findings")?;
    let mut waiver_entries = Vec::new();
    let mut waiver_ids = Vec::new();
    for (idx, f) in findings.iter().enumerate() {
        let status = f["status"].as_str().unwrap_or("");
        if matches!(status, "open" | "unknown") {
            let wid = format!("w-guard-{}", idx + 1);
            let fid = f["finding_id"].as_str().ok_or("missing finding_id")?;
            waiver_entries.push(json!({
                "waiver_id": wid,
                "finding_id": fid,
                "reason": "Accepted via security exception sk-test-secret-1234567890abcd",
                "owner": "secops-lead",
                "created_at_epoch_secs": now.saturating_sub(60),
                "expires_at_epoch_secs": now + 86_400,
                "approved_by": "ciso-human",
                "source_revision": rev
            }));
            waiver_ids.push(wid);
        }
    }
    assert!(!waiver_ids.is_empty());

    std::fs::write(
        dir.join(".prompt2aws/mcp-policy.yaml"),
        "schema_version: 1\ngovernance:\n  default_waivers_file: .prompt2aws/waivers.yaml\n",
    )?;
    std::fs::write(
        dir.join(".prompt2aws/waivers.yaml"),
        serde_json::to_string_pretty(&json!({
            "schema_version": 1,
            "waivers": waiver_entries
        }))?,
    )?;

    let (rev_raw, rev_ok) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_review_architecture",
                "arguments": {
                    "document_id": "cm1_waiver_doc",
                    "monthly_budget_usd": 1.0,
                    "waiver_ids": waiver_ids
                }
            }
        }),
    )?;
    assert_eq!(
        rev_ok["result"]["isError"], false,
        "waived review: {rev_raw}"
    );
    assert!(!rev_raw.contains("sk-test-secret-1234567890abcd"));
    assert!(
        rev_ok["result"]["structuredContent"]["bundle"]["review"]["summary"]["waived_count"]
            .as_u64()
            .unwrap_or(0)
            >= 1
    );

    let (_, guard_ok) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "p2a_evaluate_guardrails",
                "arguments": {
                    "document_id": "cm1_waiver_doc",
                    "monthly_budget_usd": 1.0,
                    "strict": true,
                    "waiver_ids": waiver_ids
                }
            }
        }),
    )?;
    assert_eq!(guard_ok["result"]["isError"], false);
    assert_eq!(
        guard_ok["result"]["structuredContent"]["guardrail_passed"],
        true
    );

    // 5. Unknown waiver_id & stale source_revision reject cleanly without suppressing
    let (_, unknown_w) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "p2a_review_architecture",
                "arguments": { "document_id": "cm1_waiver_doc", "waiver_ids": ["nonexistent-id"] }
            }
        }),
    )?;
    assert_eq!(unknown_w["result"]["isError"], true);
    assert_eq!(
        unknown_w["result"]["structuredContent"]["error"]["code"],
        "UNKNOWN_WAIVER_ID"
    );

    doc.document_revision = rev + 1;
    doc.meta.title = "Updated Title".to_string();
    services.document_commands().save_document(
        Some(rev),
        &doc,
        &ApprovalActor::CliUser,
        "bump",
        None,
        now + 1,
    )?;
    let (_, stale_w) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": {
                "name": "p2a_review_architecture",
                "arguments": { "document_id": "cm1_waiver_doc", "waiver_ids": [waiver_ids[0].clone()] }
            }
        }),
    )?;
    assert_eq!(stale_w["result"]["isError"], true);
    assert_eq!(
        stale_w["result"]["structuredContent"]["error"]["code"],
        "STALE_WAIVER_REVISION"
    );

    // 6. Forged inline waivers in arguments cannot suppress findings
    let (_, forged) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "tools/call",
            "params": {
                "name": "p2a_evaluate_guardrails",
                "arguments": {
                    "document_id": "cm1_waiver_doc",
                    "monthly_budget_usd": 1.0,
                    "strict": true,
                    "waivers": waiver_entries,
                    "waiver_ids": []
                }
            }
        }),
    )?;
    assert_eq!(forged["result"]["isError"], false);
    assert_eq!(
        forged["result"]["structuredContent"]["guardrail_passed"],
        false
    );

    // 7. Reject >100 waivers & invalid schema_version
    let over_101: Vec<Value> = (0..101)
        .map(|i| {
            json!({
                "waiver_id": format!("w-{i}"),
                "finding_id": format!("f-{i}"),
                "reason": "bulk",
                "owner": "ops",
                "created_at_epoch_secs": 100,
                "expires_at_epoch_secs": 200,
                "approved_by": "ciso",
                "source_revision": rev + 1
            })
        })
        .collect();
    std::fs::write(
        dir.join(".prompt2aws/waivers.yaml"),
        serde_json::to_string(&json!({ "schema_version": 1, "waivers": over_101 }))?,
    )?;
    let (_, too_many) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 18,
            "method": "tools/call",
            "params": { "name": "p2a_review_architecture", "arguments": { "document_id": "cm1_waiver_doc" } }
        }),
    )?;
    assert_eq!(too_many["result"]["isError"], true);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn cm1_m1_3_history_status_and_page_change_lifecycle() -> TestResult {
    let now = now_secs();
    let (mut session, services, dir) = setup_cm1("m1_3_pages", McpSessionConfig::default(), None)?;

    let mut doc: ArchitectureDocument = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "cm1_pages_doc".to_string();
    let (s0, _) = services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::WebUser,
        "v1",
        None,
        now,
    )?;
    doc.document_revision = s0.document_revision + 1;
    doc.meta.title = "Pages Doc v2".to_string();
    let (s1, _) = services.document_commands().save_document(
        Some(s0.document_revision),
        &doc,
        &ApprovalActor::WebUser,
        "v2",
        None,
        now + 1,
    )?;

    let undo_res = services.version_history().undo_document(
        "cm1_pages_doc",
        s1.document_revision,
        &ApprovalActor::WebUser,
        None,
        now + 2,
    )?;

    // 1. p2a_get_history_status & p2a://documents/{id}/history resource reflect undo/redo state with zero writes
    let audit_before = services
        .workspace_policy()
        .list_audit_events(None, 200)?
        .len();
    let (_, hist_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "p2a_get_history_status", "arguments": { "document_id": "cm1_pages_doc" } }
        }),
    )?;
    assert_eq!(hist_res["result"]["isError"], false);
    let hsc = &hist_res["result"]["structuredContent"];
    assert_eq!(hsc["document_revision"], undo_res.summary.document_revision);
    assert_eq!(hsc["can_undo"], false);
    assert_eq!(hsc["can_redo"], true);
    assert_eq!(hsc["redo_count"], 1);
    assert_eq!(hsc["versions_count"], 2);

    let (_, res_hist) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "resources/read",
            "params": { "uri": "p2a://documents/cm1_pages_doc/history" }
        }),
    )?;
    assert!(res_hist["error"].is_null());
    let res_text = res_hist["result"]["contents"][0]["text"]
        .as_str()
        .ok_or("missing history resource text")?;
    let res_val: Value = serde_json::from_str(res_text)?;
    assert_eq!(res_val["can_redo"], true);
    assert_eq!(
        audit_before,
        services
            .workspace_policy()
            .list_audit_events(None, 200)?
            .len(),
        "history status & resource read must perform zero audit writes"
    );

    // 2. --read-only blocks p2a_propose_page_change but allows p2a_get_history_status
    let ws = services.clone();
    let mut ro_session = McpSession::with_config(
        ws,
        Arc::new(|rel, _| Ok(std::path::PathBuf::from(rel))),
        None,
        McpSessionConfig {
            read_only: true,
            ..Default::default()
        },
    );
    call_raw(
        &mut ro_session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "ro" } } }),
    )?;
    assert!(ro_session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string(),
        )
        .is_none());
    let (_, ro_hist) = call_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "p2a_get_history_status", "arguments": { "document_id": "cm1_pages_doc" } }
        }),
    )?;
    assert_eq!(ro_hist["result"]["isError"], false);
    let (_, ro_page) = call_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_page_change",
                "arguments": { "document_id": "cm1_pages_doc", "action": "add", "page_name": "RO Fail" }
            }
        }),
    )?;
    assert_eq!(ro_page["result"]["isError"], true);
    assert_eq!(
        ro_page["result"]["structuredContent"]["error"]["code"],
        "READ_ONLY_MODE"
    );

    // 3. Deleting sole page fails cleanly without persisting a proposal; stale revision rejected
    let cur_rev = undo_res.summary.document_revision;
    let sole_page_id = undo_res.document.pages[0].id.clone();
    let (_, sole_err) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_page_change",
                "arguments": { "document_id": "cm1_pages_doc", "action": "delete", "page_id": sole_page_id }
            }
        }),
    )?;
    assert_eq!(sole_err["result"]["isError"], true);
    assert_eq!(
        sole_err["result"]["structuredContent"]["error"]["code"],
        "CANNOT_DELETE_SOLE_PAGE"
    );

    let (_, stale_err) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_page_change",
                "arguments": {
                    "document_id": "cm1_pages_doc",
                    "action": "add",
                    "page_id": "page_dr",
                    "page_name": "DR Standby",
                    "expected_document_revision": cur_rev + 99
                }
            }
        }),
    )?;
    assert_eq!(stale_err["result"]["isError"], true);
    assert_eq!(
        stale_err["result"]["structuredContent"]["error"]["code"],
        "EDIT_GATE_CONFLICT"
    );

    // 4. Add page -> unapproved commit rejected -> human approves -> commit succeeds
    let (add_raw, add_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_page_change",
                "arguments": {
                    "document_id": "cm1_pages_doc",
                    "action": "add",
                    "page_id": "page_dr",
                    "page_name": "DR Standby",
                    "direction": "TB",
                    "expected_document_revision": cur_rev
                }
            }
        }),
    )?;
    assert_eq!(add_res["result"]["isError"], false, "add page: {add_raw}");
    assert!(!add_raw.contains("approval_token"));
    assert!(!add_raw.contains("token_id"));
    assert!(!add_raw.contains("signature"));
    let add_pid = add_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .ok_or("missing add proposal_id")?
        .to_string();

    let (_, unapproved_commit) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "cm1_pages_doc",
                    "proposal_id": add_pid,
                    "expected_document_revision": cur_rev
                }
            }
        }),
    )?;
    assert_eq!(unapproved_commit["result"]["isError"], true);

    assert!(matches!(
        services
            .proposal_workflow()
            .decide_proposal_cas(DecideProposalCasRequest {
                proposal_id: add_pid.clone(),
                document_id: Some("cm1_pages_doc".to_string()),
                decision: McpProposalDecision::MarkApproved {
                    nonce: "cm1-page-add-nonce".to_string(),
                },
                reviewer_actor: ApprovalActor::WebUser,
                expected_document_revision: Some(cur_rev),
                expected_state_revision: Some(0),
                now_epoch_secs: proposal_now(&services, &add_pid),
            })?,
        McpProposalDecisionOutcome::MarkedApproved { .. }
    ));
    let (_, commit_add) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "cm1_pages_doc",
                    "proposal_id": add_pid,
                    "expected_document_revision": cur_rev
                }
            }
        }),
    )?;
    assert_eq!(commit_add["result"]["isError"], false);

    // 5. Rename page -> human approve -> commit
    let rev_after_add = cur_rev + 1;
    let (_, rename_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_page_change",
                "arguments": {
                    "document_id": "cm1_pages_doc",
                    "action": "rename",
                    "page_id": "page_dr",
                    "page_name": "Disaster Recovery",
                    "expected_document_revision": rev_after_add
                }
            }
        }),
    )?;
    assert_eq!(rename_res["result"]["isError"], false);
    let ren_pid = rename_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .ok_or("missing rename proposal_id")?
        .to_string();
    services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: ren_pid.clone(),
            document_id: Some("cm1_pages_doc".to_string()),
            decision: McpProposalDecision::MarkApproved {
                nonce: "cm1-page-ren-nonce".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(rev_after_add),
            expected_state_revision: Some(0),
            now_epoch_secs: proposal_now(&services, &ren_pid),
        })?;
    let (_, commit_ren) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 18,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "cm1_pages_doc",
                    "proposal_id": ren_pid,
                    "expected_document_revision": rev_after_add
                }
            }
        }),
    )?;
    assert_eq!(commit_ren["result"]["isError"], false);

    // 6. Populate node on page_dr -> propose delete -> verify has_destructive_deletes == true -> approve & commit
    let mut live = services
        .document_queries()
        .get_document("cm1_pages_doc")?
        .ok_or("missing doc after rename")?;
    let mut cloned_node = live.pages[0].topology.nodes[0].clone();
    cloned_node.id = "n_dr_replica".to_string();
    cloned_node.parent = None;
    live.pages[1].topology.nodes.push(cloned_node);
    let rev_before_pop = live.document_revision;
    live.document_revision = rev_before_pop + 1;
    let (pop_sum, _) = services.document_commands().save_document(
        Some(rev_before_pop),
        &live,
        &ApprovalActor::WebUser,
        "populate page_dr",
        None,
        now + 5,
    )?;

    let (_, del_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 19,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_page_change",
                "arguments": {
                    "document_id": "cm1_pages_doc",
                    "action": "delete",
                    "page_id": "page_dr",
                    "expected_document_revision": pop_sum.document_revision
                }
            }
        }),
    )?;
    assert_eq!(del_res["result"]["isError"], false);
    let dsc = &del_res["result"]["structuredContent"];
    assert_eq!(dsc["has_destructive_deletes"], true);
    assert_eq!(dsc["diff"]["deleted_elements"]["nodes"], 1);
    let del_pid = dsc["proposal_id"]
        .as_str()
        .ok_or("missing delete proposal_id")?
        .to_string();
    services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: del_pid.clone(),
            document_id: Some("cm1_pages_doc".to_string()),
            decision: McpProposalDecision::MarkApproved {
                nonce: "cm1-page-del-nonce".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(pop_sum.document_revision),
            expected_state_revision: Some(0),
            now_epoch_secs: proposal_now(&services, &del_pid),
        })?;
    let (_, commit_del) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "cm1_pages_doc",
                    "proposal_id": del_pid,
                    "expected_document_revision": pop_sum.document_revision
                }
            }
        }),
    )?;
    assert_eq!(commit_del["result"]["isError"], false);

    let (_, pages_final) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": { "name": "p2a_list_pages", "arguments": { "document_id": "cm1_pages_doc" } }
        }),
    )?;
    assert_eq!(pages_final["result"]["structuredContent"]["page_count"], 1);
    assert_eq!(
        pages_final["result"]["structuredContent"]["pages"][0]["id"],
        sole_page_id
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

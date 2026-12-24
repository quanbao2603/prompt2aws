//! DQA-1b / Wave U3 / Wave U7 tests for `p2a-ai-prompt/8`, `summarizer.rs` non-mutating 512-char projection,
//! `edge.description` parser/budget/redaction enforcement, stubbed provider flows, retry warning
//! feedback, and prompt context byte budgets across Standard/Long/UltraLong tiers.

pub(super) use std::collections::{BTreeMap, VecDeque};
pub(super) use std::error::Error;
pub(super) use std::future::Future;
pub(super) use std::pin::Pin;
pub(super) use std::sync::atomic::{AtomicBool, Ordering};
pub(super) use std::sync::Mutex;
pub(super) use std::task::{Context, Poll, Waker};

pub(super) use p2a_ai::healer::{
    compute_effective_long_spec_budget, run_semantic_healing_request, HealRoundOutcome,
    SemanticHealConfig, SemanticHealRequest, SemanticHealStatus,
};
pub(super) use p2a_ai::long_spec::{
    analyze_spec, run_long_spec_synthesis, LongSpecSynthesisRequest, SpecTier,
};
pub(super) use p2a_ai::parser::{
    extract_and_parse_wire_patch, inspect_wire_truncation, AI_DESCRIPTION_BUDGET_EXCEEDED,
};
pub(super) use p2a_ai::{
    ai_error_codes, build_completion_request, AiError, NoopProgressSink, PromptBuildInput,
    BLUEPRINT_DECOMPOSITION_PROMPT, FEW_SHOT_GENERATE_MULTI_TIER_EXAMPLE,
    FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE, FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE,
    LARGE_TOPOLOGY_NODE_THRESHOLD, SCOPED_PAGE_SYNTHESIS_NOTE, SYSTEM_PROMPT_VERSION,
    TRUNCATION_RECOVERY_NOTE,
};
pub(super) use p2a_catalog::CatalogRegistry;
pub(super) use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiImageAttachment, AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck,
    NetworkState, NeverCancelled, PortError, PortErrorCategory, TokenUsage,
};
pub(super) use p2a_schema::layout::LayoutOverrides;
pub(super) use p2a_schema::model::{
    ArchitecturePage, CatalogRef, Container, ContainerKind, DocumentMeta, Edge, EdgeDirection,
    FlowDirection, Node, NodeKind, Topology,
};
pub(super) use p2a_schema::patch::TopologyOperation;
pub(super) use p2a_schema::{
    apply_topology_patch, fingerprint_topology, AiSelection, ArchitectureDocument,
    CatalogEntryKind, PatchApplyOutcome, ValidationIssue, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION, MAX_AI_PAGE_DESCRIPTION_BYTES, MAX_EDGE_DESCRIPTION_BYTES,
};
pub(super) use p2a_validator::{validator_codes, ArchitectureValidator, ValidatorOptions};

pub(super) fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("future returned Pending in single-poll test executor".into()),
    }
}

pub(super) fn empty_doc(page_id: &str) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "doc_prompt_v6".to_string(),
            title: "Prompt v6 Test".to_string(),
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

pub(super) fn sample_edge(id: &str, from: &str, to: &str, label: &str, desc: Option<&str>) -> Edge {
    Edge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        label: Some(label.to_string()),
        description: desc.map(str::to_string),
        direction: EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
    }
}

pub(super) fn sample_node(id: &str, label: &str, parent: Option<&str>, slug: &str) -> Node {
    Node {
        id: id.to_string(),
        kind: NodeKind::Service,
        label: label.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        catalog_ref: Some(CatalogRef {
            catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
            entry_id: format!("service:compute:{slug}"),
            kind: CatalogEntryKind::Service,
            category: Some("compute".to_string()),
            slug: slug.to_string(),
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
    }
}

pub(super) struct StubProvider {
    replies: Mutex<VecDeque<String>>,
    pub(super) seen_requests: Mutex<Vec<AiCompletionRequest>>,
    pub(super) supports_vision: bool,
}

impl StubProvider {
    pub(super) fn new(replies: Vec<String>, supports_vision: bool) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
            seen_requests: Mutex::new(Vec::new()),
            supports_vision,
        }
    }

    pub(super) fn captured(&self) -> Vec<AiCompletionRequest> {
        self.seen_requests
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl AiProviderPort for StubProvider {
    fn provider_id(&self) -> &str {
        "stub-v6"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "stub-v6".to_string(),
            model_id: "stub-v6-model".to_string(),
            supports_structured_json: true,
            supports_vision: self.supports_vision,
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
            if let Ok(mut guard) = self.seen_requests.lock() {
                guard.push(request.clone());
            }
            let raw_content = self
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
            let content = if raw_content.contains("__COPY_FP__") {
                let fp = request
                    .user_prompt
                    .split("\"base_topology_fingerprint\":\"")
                    .nth(1)
                    .and_then(|s| s.split('"').next())
                    .unwrap_or("sha256:missing");
                raw_content.replace("__COPY_FP__", fp)
            } else {
                raw_content
            };
            Ok(AiCompletionResponse {
                provider_id: "stub-v6".to_string(),
                model_id: "stub-v6-model".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(120),
                    output_tokens: Some(180),
                    total_tokens: Some(300),
                },
            })
        })
    }
}

//! Deterministic offline `MockAiAdapter` for contract tests, CI, and offline demos.

mod vision;

use std::collections::VecDeque;
use std::sync::Mutex;

use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiDeltaSink, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, AiRetryAttemptEvent, BoxFuture, CancellationCheck,
    NetworkState, PortError, TokenUsage,
};

use crate::ai::capabilities::normalize_request_images;
use vision::{extract_wire_ids, resolve_mock_catalog_ref, synthesize_vision_mock_patch};

const MOCK_DELTA_CHUNK_BYTES: usize = 64;

/// Scripted offline AI adapter supporting multi-round self-healing tests and error injection.
#[derive(Debug)]
pub struct MockAiAdapter {
    model_id: String,
    supports_streaming: bool,
    scripted: Mutex<VecDeque<Result<String, PortError>>>,
    retry_events: Mutex<VecDeque<AiRetryAttemptEvent>>,
    recorded_requests: Mutex<Vec<AiCompletionRequest>>,
}

impl MockAiAdapter {
    pub fn with_responses(responses: Vec<Result<String, PortError>>) -> Self {
        Self {
            model_id: "mock-semantic-v1".to_string(),
            supports_streaming: false,
            scripted: Mutex::new(VecDeque::from(responses)),
            retry_events: Mutex::new(VecDeque::new()),
            recorded_requests: Mutex::new(Vec::new()),
        }
    }

    /// Convenience deterministic mock that synthesizes a valid minimal AWS serverless patch
    /// bound to whatever `target_page_id` and `base_topology_fingerprint` appear in the wire context.
    pub fn deterministic_offline() -> Self {
        Self::with_responses(Vec::new())
    }

    /// Enables or disables declared `supports_streaming` capability on this mock adapter.
    pub fn with_streaming(mut self, supports_streaming: bool) -> Self {
        self.supports_streaming = supports_streaming;
        self
    }

    /// Queues deterministic retry telemetry events emitted to `hooks.observer` on completion.
    pub fn with_retry_events(self, events: Vec<AiRetryAttemptEvent>) -> Self {
        if let Ok(mut guard) = self.retry_events.lock() {
            guard.extend(events);
        }
        self
    }

    pub fn recorded_requests(&self) -> Vec<AiCompletionRequest> {
        self.recorded_requests
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl AiProviderPort for MockAiAdapter {
    fn provider_id(&self) -> &str {
        "mock"
    }

    fn is_deterministic_offline(&self) -> bool {
        true
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "mock".to_string(),
            model_id: self.model_id.clone(),
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: false,
            supports_streaming: self.supports_streaming,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 4096,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-in-memory".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        mut request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            if hooks.require_streaming && !self.supports_streaming {
                return Err(PortError::not_supported(
                    "mock AI provider does not support streaming completions",
                ));
            }
            normalize_request_images(&mut request)?;

            if let Ok(mut guard) = self.recorded_requests.lock() {
                guard.push(request.clone());
            }

            if let Some(ref observer) = hooks.observer {
                let events: Vec<AiRetryAttemptEvent> = self
                    .retry_events
                    .lock()
                    .map(|mut q| q.drain(..).collect())
                    .unwrap_or_default();
                for ev in events {
                    observer.on_retry(&ev);
                }
            }

            let next_scripted = self.scripted.lock().ok().and_then(|mut q| q.pop_front());

            let content = match next_scripted {
                Some(Ok(body)) => body,
                Some(Err(err)) => return Err(err),
                None => synthesize_valid_mock_patch(&request),
            };

            if let Some(ref sink) = hooks.delta_sink {
                emit_mock_deltas(&content, sink.as_ref());
            }

            Ok(AiCompletionResponse {
                provider_id: "mock".to_string(),
                model_id: request.model.unwrap_or_else(|| self.model_id.clone()),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(128),
                    output_tokens: Some(96),
                    total_tokens: Some(224),
                },
            })
        })
    }
}

fn emit_mock_deltas(content: &str, sink: &dyn AiDeltaSink) {
    let mut start = 0usize;
    while start < content.len() {
        let mut end = (start + MOCK_DELTA_CHUNK_BYTES).min(content.len());
        while end > start && !content.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            end = content.len();
        }
        let chunk = &content[start..end];
        if !chunk.is_empty() {
            sink.on_delta(chunk);
        }
        start = end;
    }
}

fn synthesize_valid_mock_patch(request: &AiCompletionRequest) -> String {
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

    if !request.image_attachments.is_empty() {
        return synthesize_vision_mock_patch(request, &wire, page_id, base_fp);
    }

    let existing_node_ids = extract_wire_ids(&wire, "nodes");
    let node_id = if !existing_node_ids.contains("mock_lambda_api") {
        "mock_lambda_api"
    } else {
        "mock_lambda_worker"
    };

    let patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": base_fp,
        "summary": format!("Mock offline semantic addition of '{node_id}'"),
        "source": {
            "actor": "ai",
            "provider": "mock",
            "request_id": request.request_id
        },
        "operations": [
            {
                "op": "add_node",
                "node": {
                    "id": node_id,
                    "kind": "service",
                    "label": "AWS Lambda Handler",
                    "catalog_ref": resolve_mock_catalog_ref("aws-lambda", Some("compute"))
                }
            }
        ]
    });
    patch.to_string()
}

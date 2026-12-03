//! Deterministic offline `MockAiAdapter` for contract tests, CI, and offline demos.

use std::collections::VecDeque;
use std::sync::Mutex;

use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort, BoxFuture,
    CancellationCheck, NetworkState, PortError, TokenUsage,
};

/// Scripted offline AI adapter supporting multi-round self-healing tests and error injection.
#[derive(Debug)]
pub struct MockAiAdapter {
    model_id: String,
    scripted: Mutex<VecDeque<Result<String, PortError>>>,
    recorded_requests: Mutex<Vec<AiCompletionRequest>>,
}

impl MockAiAdapter {
    pub fn with_responses(responses: Vec<Result<String, PortError>>) -> Self {
        Self {
            model_id: "mock-semantic-v1".to_string(),
            scripted: Mutex::new(VecDeque::from(responses)),
            recorded_requests: Mutex::new(Vec::new()),
        }
    }

    /// Convenience deterministic mock that synthesizes a valid minimal AWS serverless patch
    /// bound to whatever `target_page_id` and `base_topology_fingerprint` appear in the wire context.
    pub fn deterministic_offline() -> Self {
        Self::with_responses(Vec::new())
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

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "mock".to_string(),
            model_id: self.model_id.clone(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 4096,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-in-memory".to_string(),
        }
    }

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }

            if let Ok(mut guard) = self.recorded_requests.lock() {
                guard.push(request.clone());
            }

            let next_scripted = self.scripted.lock().ok().and_then(|mut q| q.pop_front());

            let content = match next_scripted {
                Some(Ok(body)) => body,
                Some(Err(err)) => return Err(err),
                None => synthesize_valid_mock_patch(&request),
            };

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

    let existing_node_ids: std::collections::BTreeSet<String> = wire
        .get("topology")
        .and_then(|t| t.get("nodes"))
        .and_then(|n| n.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("id").and_then(|s| s.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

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
                    "catalog_ref": {
                        "catalog_id": "aws-official",
                        "entry_id": "service:compute:aws-lambda",
                        "kind": "service",
                        "category": "compute",
                        "slug": "aws-lambda"
                    }
                }
            }
        ]
    });
    patch.to_string()
}

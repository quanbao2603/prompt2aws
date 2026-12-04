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
            supports_vision: true,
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

    if !request.image_attachments.is_empty() {
        return synthesize_vision_mock_patch(request, &wire, page_id, base_fp);
    }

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

fn synthesize_vision_mock_patch(
    request: &AiCompletionRequest,
    wire: &serde_json::Value,
    page_id: &str,
    base_fp: &str,
) -> String {
    let existing_containers: std::collections::BTreeSet<String> = wire
        .get("topology")
        .and_then(|t| t.get("containers"))
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("id").and_then(|s| s.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let existing_nodes: std::collections::BTreeSet<String> = wire
        .get("topology")
        .and_then(|t| t.get("nodes"))
        .and_then(|n| n.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("id").and_then(|s| s.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let suffix = if existing_nodes.contains("vision_cloudfront") {
        "_v2"
    } else {
        ""
    };
    let mut ops: Vec<serde_json::Value> = Vec::new();

    let cloud_id = if existing_containers.contains("aws_cloud") {
        "aws_cloud".to_string()
    } else {
        let cid = format!("vision_aws_cloud{suffix}");
        ops.push(serde_json::json!({
            "op": "add_container",
            "container": {
                "id": cid,
                "kind": "aws_cloud",
                "label": "AWS Cloud"
            }
        }));
        cid
    };

    let vpc_id = format!("vision_vpc{suffix}");
    let pub_sub_id = format!("vision_public_subnet{suffix}");
    let priv_sub_id = format!("vision_private_subnet{suffix}");

    ops.push(serde_json::json!({
        "op": "add_container",
        "container": {
            "id": vpc_id,
            "kind": "vpc",
            "label": "Vision VPC",
            "subtitle": "10.0.0.0/16",
            "parent": cloud_id
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_container",
        "container": {
            "id": pub_sub_id,
            "kind": "public_subnet",
            "label": "Public Subnet",
            "subtitle": "10.0.1.0/24",
            "parent": vpc_id
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_container",
        "container": {
            "id": priv_sub_id,
            "kind": "private_subnet",
            "label": "Private Subnet",
            "subtitle": "10.0.10.0/24",
            "parent": vpc_id
        }
    }));

    let cf_id = format!("vision_cloudfront{suffix}");
    let s3_id = format!("vision_s3{suffix}");
    let alb_id = format!("vision_alb{suffix}");
    let ecs_id = format!("vision_ecs{suffix}");
    let rds_id = format!("vision_rds{suffix}");

    ops.push(serde_json::json!({
        "op": "add_node",
        "node": {
            "id": cf_id,
            "kind": "service",
            "label": "Amazon CloudFront",
            "parent": cloud_id,
            "catalog_ref": {
                "catalog_id": "aws-icons",
                "entry_id": "service:networking-content-delivery:amazon-cloudfront",
                "kind": "service",
                "category": "networking-content-delivery",
                "slug": "amazon-cloudfront",
                "asset": "icons/services/networking-content-delivery/amazon-cloudfront.svg"
            }
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_node",
        "node": {
            "id": s3_id,
            "kind": "service",
            "label": "Amazon S3",
            "subtitle": "Static Assets",
            "parent": cloud_id,
            "catalog_ref": {
                "catalog_id": "aws-icons",
                "entry_id": "service:storage:amazon-simple-storage-service",
                "kind": "service",
                "category": "storage",
                "slug": "amazon-simple-storage-service",
                "asset": "icons/services/storage/amazon-simple-storage-service.svg"
            }
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_node",
        "node": {
            "id": alb_id,
            "kind": "service",
            "label": "Application Load Balancer",
            "parent": pub_sub_id,
            "catalog_ref": {
                "catalog_id": "aws-icons",
                "entry_id": "service:networking-content-delivery:elastic-load-balancing",
                "kind": "service",
                "category": "networking-content-delivery",
                "slug": "elastic-load-balancing",
                "asset": "icons/services/networking-content-delivery/elastic-load-balancing.svg"
            }
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_node",
        "node": {
            "id": ecs_id,
            "kind": "service",
            "label": "Amazon ECS",
            "subtitle": "App Service",
            "parent": priv_sub_id,
            "catalog_ref": {
                "catalog_id": "aws-icons",
                "entry_id": "service:containers:amazon-elastic-container-service",
                "kind": "service",
                "category": "containers",
                "slug": "amazon-elastic-container-service",
                "asset": "icons/services/containers/amazon-elastic-container-service.svg"
            }
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_node",
        "node": {
            "id": rds_id,
            "kind": "service",
            "label": "Amazon RDS",
            "subtitle": "Multi-AZ PostgreSQL",
            "parent": priv_sub_id,
            "catalog_ref": {
                "catalog_id": "aws-icons",
                "entry_id": "service:databases:amazon-rds",
                "kind": "service",
                "category": "databases",
                "slug": "amazon-rds",
                "asset": "icons/services/databases/amazon-rds.svg"
            }
        }
    }));

    ops.push(serde_json::json!({
        "op": "add_edge",
        "edge": {
            "id": format!("edge_vision_cf_s3{suffix}"),
            "from": cf_id,
            "to": s3_id,
            "label": "Static Origin",
            "direction": "one_way"
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_edge",
        "edge": {
            "id": format!("edge_vision_cf_alb{suffix}"),
            "from": cf_id,
            "to": alb_id,
            "label": "HTTPS",
            "direction": "one_way"
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_edge",
        "edge": {
            "id": format!("edge_vision_alb_ecs{suffix}"),
            "from": alb_id,
            "to": ecs_id,
            "label": "HTTP 8080",
            "direction": "one_way"
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_edge",
        "edge": {
            "id": format!("edge_vision_ecs_rds{suffix}"),
            "from": ecs_id,
            "to": rds_id,
            "label": "PostgreSQL",
            "direction": "one_way"
        }
    }));

    let patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": base_fp,
        "summary": "Reconstructed multi-tier AWS architecture from uploaded diagram image (CloudFront + S3 + ALB + ECS + RDS)",
        "source": {
            "actor": "ai",
            "provider": "mock",
            "request_id": request.request_id
        },
        "operations": ops
    });
    patch.to_string()
}

//! Deterministic offline `MockAiAdapter` for contract tests, CI, and offline demos.

use std::collections::{BTreeSet, VecDeque};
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

fn extract_wire_ids(wire: &serde_json::Value, key: &str) -> BTreeSet<String> {
    wire.get("topology")
        .and_then(|t| t.get(key))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("id").and_then(|s| s.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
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
                    "catalog_ref": {
                        "catalog_id": p2a_schema::AWS_CATALOG_ID,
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

struct VisionPatchIds {
    cloud_id: String,
    vpc_id: String,
    pub_sub_id: String,
    priv_sub_id: String,
    cf_id: String,
    s3_id: String,
    alb_id: String,
    ecs_id: String,
    rds_id: String,
}

impl VisionPatchIds {
    fn new(suffix: &str, cloud_exists: bool) -> Self {
        let cloud_id = if cloud_exists {
            "aws_cloud".to_string()
        } else {
            format!("vision_aws_cloud{suffix}")
        };
        Self {
            cloud_id,
            vpc_id: format!("vision_vpc{suffix}"),
            pub_sub_id: format!("vision_public_subnet{suffix}"),
            priv_sub_id: format!("vision_private_subnet{suffix}"),
            cf_id: format!("vision_cloudfront{suffix}"),
            s3_id: format!("vision_s3{suffix}"),
            alb_id: format!("vision_alb{suffix}"),
            ecs_id: format!("vision_ecs{suffix}"),
            rds_id: format!("vision_rds{suffix}"),
        }
    }
}

struct VisionServiceNodeSpec<'a> {
    id: &'a str,
    label: &'a str,
    subtitle: Option<&'a str>,
    parent: &'a str,
    category: &'a str,
    slug: &'a str,
}

fn build_vision_service_node_op(spec: VisionServiceNodeSpec<'_>) -> serde_json::Value {
    let mut node = serde_json::json!({
        "id": spec.id,
        "kind": "service",
        "label": spec.label,
        "parent": spec.parent,
        "catalog_ref": {
            "catalog_id": "aws-icons",
            "entry_id": format!("service:{}:{}", spec.category, spec.slug),
            "kind": "service",
            "category": spec.category,
            "slug": spec.slug,
            "asset": format!("icons/services/{}/{}.svg", spec.category, spec.slug)
        }
    });
    if let Some(sub) = spec.subtitle {
        node["subtitle"] = serde_json::Value::String(sub.to_string());
    }
    serde_json::json!({
        "op": "add_node",
        "node": node
    })
}

fn push_vision_container_ops(
    ops: &mut Vec<serde_json::Value>,
    ids: &VisionPatchIds,
    cloud_exists: bool,
) {
    if !cloud_exists {
        ops.push(serde_json::json!({
            "op": "add_container",
            "container": {
                "id": ids.cloud_id,
                "kind": "aws_cloud",
                "label": "AWS Cloud"
            }
        }));
    }
    ops.push(serde_json::json!({
        "op": "add_container",
        "container": {
            "id": ids.vpc_id,
            "kind": "vpc",
            "label": "Vision VPC",
            "subtitle": "10.0.0.0/16",
            "parent": ids.cloud_id
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_container",
        "container": {
            "id": ids.pub_sub_id,
            "kind": "public_subnet",
            "label": "Public Subnet",
            "subtitle": "10.0.1.0/24",
            "parent": ids.vpc_id
        }
    }));
    ops.push(serde_json::json!({
        "op": "add_container",
        "container": {
            "id": ids.priv_sub_id,
            "kind": "private_subnet",
            "label": "Private Subnet",
            "subtitle": "10.0.10.0/24",
            "parent": ids.vpc_id
        }
    }));
}

fn push_vision_node_ops(ops: &mut Vec<serde_json::Value>, ids: &VisionPatchIds) {
    let specs = [
        VisionServiceNodeSpec {
            id: &ids.cf_id,
            label: "Amazon CloudFront",
            subtitle: None,
            parent: &ids.cloud_id,
            category: "networking-content-delivery",
            slug: "amazon-cloudfront",
        },
        VisionServiceNodeSpec {
            id: &ids.s3_id,
            label: "Amazon S3",
            subtitle: Some("Static Assets"),
            parent: &ids.cloud_id,
            category: "storage",
            slug: "amazon-simple-storage-service",
        },
        VisionServiceNodeSpec {
            id: &ids.alb_id,
            label: "Application Load Balancer",
            subtitle: None,
            parent: &ids.pub_sub_id,
            category: "networking-content-delivery",
            slug: "elastic-load-balancing",
        },
        VisionServiceNodeSpec {
            id: &ids.ecs_id,
            label: "Amazon ECS",
            subtitle: Some("App Service"),
            parent: &ids.priv_sub_id,
            category: "containers",
            slug: "amazon-elastic-container-service",
        },
        VisionServiceNodeSpec {
            id: &ids.rds_id,
            label: "Amazon RDS",
            subtitle: Some("Multi-AZ PostgreSQL"),
            parent: &ids.priv_sub_id,
            category: "databases",
            slug: "amazon-rds",
        },
    ];
    for spec in specs {
        ops.push(build_vision_service_node_op(spec));
    }
}

fn push_vision_edge_ops(ops: &mut Vec<serde_json::Value>, ids: &VisionPatchIds, suffix: &str) {
    let edges = [
        ("edge_vision_cf_s3", &ids.cf_id, &ids.s3_id, "Static Origin"),
        ("edge_vision_cf_alb", &ids.cf_id, &ids.alb_id, "HTTPS"),
        ("edge_vision_alb_ecs", &ids.alb_id, &ids.ecs_id, "HTTP 8080"),
        (
            "edge_vision_ecs_rds",
            &ids.ecs_id,
            &ids.rds_id,
            "PostgreSQL",
        ),
    ];
    for (prefix, from, to, label) in edges {
        ops.push(serde_json::json!({
            "op": "add_edge",
            "edge": {
                "id": format!("{prefix}{suffix}"),
                "from": from,
                "to": to,
                "label": label,
                "direction": "one_way"
            }
        }));
    }
}

fn synthesize_vision_mock_patch(
    request: &AiCompletionRequest,
    wire: &serde_json::Value,
    page_id: &str,
    base_fp: &str,
) -> String {
    let existing_containers = extract_wire_ids(wire, "containers");
    let existing_nodes = extract_wire_ids(wire, "nodes");

    let suffix = if existing_nodes.contains("vision_cloudfront") {
        "_v2"
    } else {
        ""
    };
    let cloud_exists = existing_containers.contains("aws_cloud");
    let ids = VisionPatchIds::new(suffix, cloud_exists);

    let mut ops: Vec<serde_json::Value> = Vec::new();
    push_vision_container_ops(&mut ops, &ids, cloud_exists);
    push_vision_node_ops(&mut ops, &ids);
    push_vision_edge_ops(&mut ops, &ids, suffix);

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

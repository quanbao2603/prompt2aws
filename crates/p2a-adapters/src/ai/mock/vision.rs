use std::collections::BTreeSet;
use std::sync::OnceLock;

use p2a_catalog::CatalogRegistry;
use p2a_ports::AiCompletionRequest;

fn embedded_mock_catalog() -> Option<&'static CatalogRegistry> {
    static CATALOG: OnceLock<Option<CatalogRegistry>> = OnceLock::new();
    CATALOG
        .get_or_init(|| CatalogRegistry::from_embedded().ok())
        .as_ref()
}

pub(super) fn resolve_mock_catalog_ref(
    slug: &str,
    category_hint: Option<&str>,
) -> serde_json::Value {
    if let Some(entry) = embedded_mock_catalog().and_then(|reg| reg.resolve_alias(slug)) {
        return serde_json::json!({
            "catalog_id": p2a_schema::AWS_CATALOG_ID,
            "entry_id": entry.id,
            "kind": entry.kind,
            "category": entry.category,
            "slug": entry.slug,
            "asset": entry.asset,
        });
    }
    let mut obj = serde_json::json!({
        "catalog_id": p2a_schema::AWS_CATALOG_ID,
        "kind": "service",
        "slug": slug,
    });
    if let Some(cat) = category_hint {
        obj["category"] = serde_json::Value::String(cat.to_string());
    }
    obj
}

pub(super) fn extract_wire_ids(wire: &serde_json::Value, key: &str) -> BTreeSet<String> {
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
        "catalog_ref": resolve_mock_catalog_ref(spec.slug, Some(spec.category))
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
    for (id, kind, label, subtitle, parent) in [
        (
            &ids.vpc_id,
            "vpc",
            "Vision VPC",
            "10.0.0.0/16",
            &ids.cloud_id,
        ),
        (
            &ids.pub_sub_id,
            "public_subnet",
            "Public Subnet",
            "10.0.1.0/24",
            &ids.vpc_id,
        ),
        (
            &ids.priv_sub_id,
            "private_subnet",
            "Private Subnet",
            "10.0.10.0/24",
            &ids.vpc_id,
        ),
    ] {
        ops.push(serde_json::json!({
            "op": "add_container",
            "container": { "id": id, "kind": kind, "label": label, "subtitle": subtitle, "parent": parent }
        }));
    }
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
    for (prefix, from, to, label) in [
        ("edge_vision_cf_s3", &ids.cf_id, &ids.s3_id, "Static Origin"),
        ("edge_vision_cf_alb", &ids.cf_id, &ids.alb_id, "HTTPS"),
        ("edge_vision_alb_ecs", &ids.alb_id, &ids.ecs_id, "HTTP 8080"),
        (
            "edge_vision_ecs_rds",
            &ids.ecs_id,
            &ids.rds_id,
            "PostgreSQL",
        ),
    ] {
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

pub(super) fn synthesize_vision_mock_patch(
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

    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": base_fp,
        "summary": "Reconstructed multi-tier AWS architecture from uploaded diagram image (CloudFront + S3 + ALB + ECS + RDS)",
        "source": { "actor": "ai", "provider": "mock", "request_id": request.request_id },
        "operations": ops
    })
    .to_string()
}

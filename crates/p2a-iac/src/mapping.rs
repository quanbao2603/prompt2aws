//! AWS catalog-to-Terraform resource type resolution and topology hierarchy lookups.

use std::collections::BTreeMap;

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::model::{
    ArchitecturePage, AwsResourceRef, CatalogEntryKind, CatalogRef, ContainerIacSlot, Node,
    NodeIacSlot, NodeKind,
};
use p2a_schema::{Container, ContainerKind};
use serde_json::Value;

use crate::hcl_emit::hcl_ident;
use crate::types::IacWarning;

/// Resolved Terraform node addresses, resource types, and unmapped node diagnostics.
pub(crate) struct NodeMappingResult {
    pub(crate) node_tf_type: BTreeMap<String, String>,
    pub(crate) unmapped_ids: Vec<String>,
    pub(crate) warnings: Vec<IacWarning>,
}

/// Pre-registers all mapped node resource addresses so `depends_on` resolves cleanly across edges.
pub(crate) fn resolve_node_mappings(
    page: &ArchitecturePage,
    registry: &CatalogRegistry,
    tf_ref_by_element: &mut BTreeMap<String, String>,
) -> NodeMappingResult {
    let mut node_tf_type = BTreeMap::new();
    let mut unmapped_ids = Vec::new();
    let mut warnings = Vec::new();

    for node in &page.topology.nodes {
        let explicit = node.iac.as_ref().and_then(|s| s.resource_type.clone());
        let curated =
            node.catalog_ref
                .as_ref()
                .and_then(|cref| match registry.rule_for(&cref.entry_id) {
                    ResolvedRule::Curated(rule) => rule.terraform_resource.clone(),
                    ResolvedRule::Fallback(_) => None,
                });
        let inferred = node
            .catalog_ref
            .as_ref()
            .and_then(|cref| infer_terraform_resource_by_slug(&cref.slug))
            .map(str::to_string);

        if let Some(tf_type) = explicit.or(curated).or(inferred) {
            let ident = node
                .iac
                .as_ref()
                .and_then(|s| s.resource_name.as_deref())
                .map(hcl_ident)
                .unwrap_or_else(|| hcl_ident(&node.id));
            let addr = format!("{tf_type}.{ident}");
            tf_ref_by_element.insert(node.id.clone(), addr);
            node_tf_type.insert(node.id.clone(), tf_type);
        } else {
            unmapped_ids.push(node.id.clone());
            warnings.push(IacWarning {
                code: "IAC_UNSUPPORTED_RESOURCE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "node '{}' has no curated Terraform resource template; omitted from main.tf",
                    node.id
                ),
            });
        }
    }

    NodeMappingResult {
        node_tf_type,
        unmapped_ids,
        warnings,
    }
}

pub(crate) fn find_ancestor_vpc<'a>(
    parent: &'a Option<String>,
    containers: &'a [Container],
) -> Option<&'a str> {
    let mut cur = parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|c| c.id == id)?;
        if found.kind == ContainerKind::Vpc {
            return Some(found.id.as_str());
        }
        cur = found.parent.as_deref();
    }
    None
}

pub(crate) fn infer_terraform_resource_by_slug(raw_slug: &str) -> Option<&'static str> {
    let s = raw_slug.to_ascii_lowercase();
    const PATTERNS: &[(&[&str], &str)] = &[
        (&["cloudfront"], "aws_cloudfront_distribution"),
        (
            &["load-balancer", "load_balancer", "alb", "nlb", "elb"],
            "aws_lb",
        ),
        (&["api-gateway", "api_gateway"], "aws_apigatewayv2_api"),
        (&["rds", "aurora", "relational-database"], "aws_db_instance"),
        (
            &["elasticache", "redis", "memcached"],
            "aws_elasticache_replication_group",
        ),
        (
            &["internet-gateway", "internet_gateway"],
            "aws_internet_gateway",
        ),
        (&["nat-gateway", "nat_gateway"], "aws_nat_gateway"),
        (&["identity-and-access-management", "iam"], "aws_iam_role"),
        (&["simple-storage-service"], "aws_s3_bucket"),
        (&["dynamodb"], "aws_dynamodb_table"),
        (&["simple-queue-service"], "aws_sqs_queue"),
        (&["simple-notification-service"], "aws_sns_topic"),
        (&["lambda"], "aws_lambda_function"),
        (&["elastic-container-service", "fargate"], "aws_ecs_cluster"),
        (&["elastic-kubernetes-service"], "aws_eks_cluster"),
        (&["elastic-container-registry"], "aws_ecr_repository"),
        (&["ec2"], "aws_instance"),
        (&["route-53", "route_53"], "aws_route53_zone"),
        (&["waf"], "aws_wafv2_web_acl"),
        (&["cognito"], "aws_cognito_user_pool"),
        (&["eventbridge"], "aws_cloudwatch_event_bus"),
        (
            &["step-functions", "step_functions"],
            "aws_sfn_state_machine",
        ),
        (&["cloudwatch"], "aws_cloudwatch_log_group"),
        (&["kms", "key-management"], "aws_kms_key"),
        (
            &["secrets-manager", "secrets_manager"],
            "aws_secretsmanager_secret",
        ),
        (&["kinesis"], "aws_kinesis_stream"),
        (&["efs"], "aws_efs_file_system"),
        (&["athena"], "aws_athena_workgroup"),
        (&["glue"], "aws_glue_catalog_database"),
    ];
    const EXACT_MATCHES: &[(&str, &str)] = &[
        ("igw", "aws_internet_gateway"),
        ("nat", "aws_nat_gateway"),
        ("s3", "aws_s3_bucket"),
        ("sqs", "aws_sqs_queue"),
        ("sns", "aws_sns_topic"),
        ("ecs", "aws_ecs_cluster"),
        ("eks", "aws_eks_cluster"),
        ("ecr", "aws_ecr_repository"),
    ];

    // Check patterns in exact legacy priority order (exact slugs checked alongside their group).
    if let Some((_, tf)) = EXACT_MATCHES.iter().find(|(exact, _)| s == *exact) {
        return Some(tf);
    }
    for (needles, tf) in PATTERNS {
        if needles.iter().any(|n| s.contains(n)) {
            return Some(tf);
        }
    }
    None
}

/// Shared catalog descriptor for offline Terraform / CloudFormation resource imports.
#[derive(Clone)]
pub(crate) struct ImportedNodeSpec {
    pub(crate) slug: &'static str,
    pub(crate) entry_id: &'static str,
    pub(crate) category: &'static str,
    pub(crate) kind: NodeKind,
}

pub(crate) fn build_root_cloud_container(label: &str, source_id: &str) -> Container {
    Container {
        id: "aws_cloud".to_string(),
        kind: ContainerKind::AwsCloud,
        label: label.to_string(),
        subtitle: Some(source_id.to_string()),
        parent: None,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }
}

pub(crate) fn build_imported_container(
    id: String,
    kind: ContainerKind,
    label: &str,
    resource_type: &str,
    metadata: BTreeMap<String, Value>,
    aws_ref: Option<AwsResourceRef>,
) -> Container {
    Container {
        id,
        kind,
        label: label.to_string(),
        subtitle: Some(resource_type.to_string()),
        parent: Some("aws_cloud".to_string()),
        icon_ref: None,
        border_style: None,
        metadata,
        iac: Some(ContainerIacSlot {
            resource_type: Some(resource_type.to_string()),
            resource_name: Some(label.to_string()),
            custom_args: BTreeMap::new(),
        }),
        aws_ref,
    }
}

pub(crate) fn build_imported_node(
    id: String,
    spec: ImportedNodeSpec,
    label: &str,
    resource_type: &str,
    metadata: BTreeMap<String, Value>,
    aws_ref: Option<AwsResourceRef>,
) -> Node {
    Node {
        id,
        kind: spec.kind,
        label: label.to_string(),
        subtitle: Some(resource_type.to_string()),
        parent: Some("aws_cloud".to_string()),
        catalog_ref: Some(CatalogRef {
            catalog_id: "aws-icons".to_string(),
            entry_id: spec.entry_id.to_string(),
            kind: CatalogEntryKind::Service,
            category: Some(spec.category.to_string()),
            slug: spec.slug.to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata,
        iac: Some(NodeIacSlot {
            resource_type: Some(resource_type.to_string()),
            resource_name: Some(label.to_string()),
            custom_args: BTreeMap::new(),
        }),
        pricing: None,
        simulation: None,
        aws_ref,
        custom_data: BTreeMap::new(),
    }
}

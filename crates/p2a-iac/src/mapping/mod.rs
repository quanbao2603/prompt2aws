//! AWS catalog-to-Terraform resource type resolution, serverless capability hints, and topology lookups.

mod serverless;
mod slugs;

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::model::{
    ArchitecturePage, AwsResourceRef, CatalogEntryKind, CatalogRef, ContainerIacSlot, Node,
    NodeIacSlot, NodeKind,
};
use p2a_schema::{Container, ContainerKind};
use serde_json::Value;

use crate::hcl_emit::hcl_ident;
use crate::types::IacWarning;

use serverless::refine_serverless_tf_type;
pub(crate) use serverless::{is_bedrock_target_node, resolve_ssm_param_type, SsmParamType};
pub use slugs::infer_terraform_resource_by_slug;

/// Resolved Terraform node addresses, resource types, Bedrock API targets, and diagnostics.
pub(crate) struct NodeMappingResult {
    pub(crate) node_tf_type: BTreeMap<String, String>,
    pub(crate) bedrock_targets: BTreeSet<String>,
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
    let mut bedrock_targets = BTreeSet::new();
    let mut unmapped_ids = Vec::new();
    let mut warnings = Vec::new();

    for node in &page.topology.nodes {
        let explicit = node.iac.as_ref().and_then(|s| s.resource_type.clone());
        let meta_tf = node
            .metadata
            .get("terraform_type")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| cfn_meta_to_tf(node));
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

        // Bedrock Runtime API targets (e.g. Converse/InvokeModel without explicit custom model)
        // are wired via IAM execution-role policies rather than provisioned as custom models.
        if explicit.is_none() && meta_tf.is_none() && is_bedrock_target_node(node) {
            bedrock_targets.insert(node.id.clone());
            continue;
        }

        let resolved = explicit
            .or(meta_tf)
            .or_else(|| refine_serverless_tf_type(node, curated.or(inferred)));

        if let Some(tf_type) = resolved {
            if matches!(
                tf_type.as_str(),
                "aws_bedrock_custom_model" | "aws_bedrock_inference_profile"
            ) {
                bedrock_targets.insert(node.id.clone());
            }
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
        bedrock_targets,
        unmapped_ids,
        warnings,
    }
}

fn cfn_meta_to_tf(node: &Node) -> Option<String> {
    let cfn = node
        .metadata
        .get("cfn_resource_type")
        .and_then(Value::as_str)?;
    let tf = match cfn {
        "AWS::Events::Rule" => "aws_cloudwatch_event_rule",
        "AWS::Events::EventBus" => "aws_cloudwatch_event_bus",
        "AWS::CloudWatch::Alarm" => "aws_cloudwatch_metric_alarm",
        "AWS::Logs::LogGroup" => "aws_cloudwatch_log_group",
        "AWS::SSM::Parameter" => "aws_ssm_parameter",
        "AWS::Lambda::Permission" => "aws_lambda_permission",
        _ => return None,
    };
    Some(tf.to_string())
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

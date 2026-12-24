//! AWS catalog-to-Terraform resource type resolution, serverless capability hints, and topology lookups.

mod serverless;
mod slugs;

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::model::{ArchitecturePage, Node};
use serde_json::Value;

use crate::descriptors::by_tf_type;
use crate::hcl_emit::hcl_ident;
use crate::model_helpers::tf_type_from_cfn_meta;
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
            if by_tf_type(&tf_type).is_some_and(|d| d.is_bedrock_target) {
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
    tf_type_from_cfn_meta(cfn).map(str::to_string)
}

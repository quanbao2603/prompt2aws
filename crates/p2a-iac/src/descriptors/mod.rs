//! Single canonical descriptor table (`AWS_RESOURCE_DESCRIPTORS`) for `p2a-iac` (`Wave S3-2`).
//!
//! Declares all bidirectional mappings in one place:
//! `catalog_slug <-> tf_type <-> cfn_type <-> cdk_construct <-> iam_default_actions <-> security_pattern <-> default_resource_props`.

mod companion_resources;
mod core_foundation;
mod core_workloads;
mod extended_platform;
mod extended_serverless_ai;
mod static_props;
pub(crate) mod types;

use std::sync::LazyLock;

use p2a_schema::model::EdgeRelation;

pub(crate) use types::BASE_DESCRIPTOR;
pub use types::{
    AwsResourceDescriptor, AwsResourceKey, CatalogMappingMeta, CdkConstructSpec, CdkTemplateKind,
    CfnResourceTemplate, CfnStaticProp, DefaultResourceProps, HclResourceTemplate,
    IamDefaultActions, ResourceKindClass, SecurityPattern, SecurityTier,
};
/// Single canonical table uniting all AWS resource mappings across `p2a-iac`.
pub static AWS_RESOURCE_DESCRIPTORS: LazyLock<Vec<AwsResourceDescriptor>> = LazyLock::new(|| {
    let mut all = Vec::with_capacity(
        core_foundation::CORE_FOUNDATION_DESCRIPTORS.len()
            + core_workloads::CORE_WORKLOAD_DESCRIPTORS.len()
            + extended_platform::EXTENDED_PLATFORM_DESCRIPTORS.len()
            + extended_serverless_ai::EXTENDED_SERVERLESS_AI_DESCRIPTORS.len()
            + companion_resources::COMPANION_DESCRIPTORS.len(),
    );
    all.extend_from_slice(core_foundation::CORE_FOUNDATION_DESCRIPTORS);
    all.extend_from_slice(core_workloads::CORE_WORKLOAD_DESCRIPTORS);
    all.extend_from_slice(extended_platform::EXTENDED_PLATFORM_DESCRIPTORS);
    all.extend_from_slice(extended_serverless_ai::EXTENDED_SERVERLESS_AI_DESCRIPTORS);
    all.extend_from_slice(companion_resources::COMPANION_DESCRIPTORS);
    all
});

pub fn descriptor(key: AwsResourceKey) -> &'static AwsResourceDescriptor {
    AWS_RESOURCE_DESCRIPTORS
        .iter()
        .find(|d| d.key == key)
        .unwrap_or(&core_foundation::CORE_FOUNDATION_DESCRIPTORS[0])
}

pub fn by_tf_type(tf_type: &str) -> Option<&'static AwsResourceDescriptor> {
    AWS_RESOURCE_DESCRIPTORS.iter().find(|d| {
        !d.tf_type.is_empty() && (d.tf_type == tf_type || d.tf_aliases.contains(&tf_type))
    })
}

pub fn by_cfn_type(cfn_type: &str) -> Option<&'static AwsResourceDescriptor> {
    AWS_RESOURCE_DESCRIPTORS
        .iter()
        .find(|d| d.cfn_type == Some(cfn_type) || d.cfn_aliases.contains(&cfn_type))
}

pub fn infer_tf_type_by_slug(raw_slug: &str) -> Option<&'static str> {
    let s = raw_slug.to_ascii_lowercase();
    if let Some(d) = AWS_RESOURCE_DESCRIPTORS
        .iter()
        .find(|d| !d.tf_type.is_empty() && d.slug_exact_aliases.iter().any(|a| *a == s))
    {
        return Some(d.tf_type);
    }
    AWS_RESOURCE_DESCRIPTORS
        .iter()
        .filter(|d| !d.tf_type.is_empty() && d.slug_patterns.iter().any(|p| s.contains(p)))
        .min_by_key(|d| d.slug_match_order)
        .map(|d| d.tf_type)
}

pub(crate) fn iam_actions_for_tf(
    tf_type: &str,
    relation: Option<EdgeRelation>,
) -> Option<&'static [&'static str]> {
    let iam = by_tf_type(tf_type)?.iam_default_actions?;
    if iam.write_actions.is_empty() {
        return None;
    }
    let ro = matches!(relation, Some(EdgeRelation::DataRead));
    Some(if ro && !iam.read_actions.is_empty() {
        iam.read_actions
    } else {
        iam.write_actions
    })
}

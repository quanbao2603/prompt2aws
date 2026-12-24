use p2a_schema::model::ContainerKind;

use crate::descriptors::{by_tf_type, AwsResourceKey, ResourceKindClass};
use crate::model_helpers::ImportedNodeSpec;
use crate::node_args::imported_node_spec;

/// Maps a Terraform `aws_*` resource type to either a container kind or an [`ImportedNodeSpec`].
pub(crate) enum TfMapping {
    Container(ContainerKind),
    Node(ImportedNodeSpec),
}

pub(crate) fn map_terraform_resource_type(tf_type: &str, body_hint: &str) -> Option<TfMapping> {
    let desc = by_tf_type(tf_type).filter(|d| d.tf_resource_importable)?;
    match desc.role {
        ResourceKindClass::Container(ref ckind) => {
            if desc.key == AwsResourceKey::Subnet {
                let kind = if body_hint.contains("map_public_ip_on_launch = true")
                    || body_hint.to_ascii_lowercase().contains("public")
                {
                    ContainerKind::PublicSubnet
                } else {
                    ContainerKind::PrivateSubnet
                };
                Some(TfMapping::Container(kind))
            } else {
                Some(TfMapping::Container(ckind.clone()))
            }
        }
        ResourceKindClass::Node(_) => imported_node_spec(desc).map(TfMapping::Node),
        ResourceKindClass::CompanionOnly | ResourceKindClass::UtilityDataSource => None,
    }
}

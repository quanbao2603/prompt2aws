use crate::descriptors::infer_tf_type_by_slug;

/// Infers the canonical Terraform `aws_*` resource type from a catalog service slug or alias.
pub fn infer_terraform_resource_by_slug(raw_slug: &str) -> Option<&'static str> {
    infer_tf_type_by_slug(raw_slug)
}

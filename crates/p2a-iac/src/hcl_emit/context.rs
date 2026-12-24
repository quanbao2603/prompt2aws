//! Shared Terraform HCL resource emission context.

use super::SubnetRefs;
use p2a_schema::{ArchitecturePage, Node};
use std::collections::BTreeMap;
pub(super) struct HclResourceCtx<'a> {
    pub(super) page: &'a ArchitecturePage,
    pub(super) node_tf_type: &'a BTreeMap<String, String>,
    pub(super) tf_type: &'a str,
    pub(super) ident: &'a str,
    pub(super) node: &'a Node,
    pub(super) vpc_ref: Option<&'a str>,
    pub(super) subnets: &'a SubnetRefs,
}

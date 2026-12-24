//! Edge-driven Security Group, Lambda resource permission & least-privilege IAM emitter (`security.tf`).
//!
//! Deduplicates against existing SG containers and IAM roles in `tf_ref_by_element`,
//! uses single-line `jsonencode({...})` (for `hcl_validate::scan_line_braces`), and
//! emits zero `*` wildcards or `0.0.0.0/0` DB/cache rules.

mod bedrock;
mod bedrock_config;
mod iam;
mod security_groups;

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitecturePage, Node};

use crate::types::IacWarning;
pub(crate) use bedrock::resolve_bedrock_grant;

/// Input bundle for [`emit_security_and_iam`].
pub(crate) struct SecurityEmitRequest<'a> {
    pub(crate) header: &'a str,
    pub(crate) page: &'a ArchitecturePage,
    pub(crate) node_tf_type: &'a BTreeMap<String, String>,
    pub(crate) bedrock_targets: &'a BTreeSet<String>,
    pub(crate) existing_addrs: &'a BTreeSet<String>,
    pub(crate) tf_ref_by_element: &'a BTreeMap<String, String>,
}

/// Output produced by [`emit_security_and_iam`].
pub(crate) struct SecurityEmitOutput {
    pub(crate) security_tf: String,
    pub(crate) emitted_resources: Vec<String>,
    pub(crate) warnings: Vec<IacWarning>,
}

pub(super) struct SecCtx<'a> {
    pub(super) out: String,
    pub(super) page: &'a ArchitecturePage,
    pub(super) nodes_by_id: BTreeMap<&'a str, &'a Node>,
    pub(super) node_tf_type: &'a BTreeMap<String, String>,
    pub(super) bedrock_targets: &'a BTreeSet<String>,
    pub(super) tf_ref_by_element: &'a BTreeMap<String, String>,
    pub(super) used_addrs: BTreeSet<String>,
    pub(super) emitted_resources: Vec<String>,
    pub(super) warnings: Vec<IacWarning>,
    pub(super) sg_cache: BTreeMap<String, String>,
}

/// Emits edge-driven VPC security groups/rules, Lambda invoke permissions, and least-privilege IAM roles/policies.
pub(crate) fn emit_security_and_iam(req: &SecurityEmitRequest<'_>) -> SecurityEmitOutput {
    let mut used_addrs = req.existing_addrs.clone();
    for addr in req.tf_ref_by_element.values() {
        used_addrs.insert(addr.clone());
    }
    let nodes_by_id = req
        .page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let mut ctx = SecCtx {
        out: String::from(req.header),
        page: req.page,
        nodes_by_id,
        node_tf_type: req.node_tf_type,
        bedrock_targets: req.bedrock_targets,
        tf_ref_by_element: req.tf_ref_by_element,
        used_addrs,
        emitted_resources: Vec::new(),
        warnings: Vec::new(),
        sg_cache: BTreeMap::new(),
    };
    ctx.emit_security_groups();
    ctx.emit_lambda_resource_permissions();
    ctx.emit_iam_least_privilege();
    ctx.emit_bedrock_guardrails_and_logging();
    SecurityEmitOutput {
        security_tf: ctx.out,
        emitted_resources: ctx.emitted_resources,
        warnings: ctx.warnings,
    }
}

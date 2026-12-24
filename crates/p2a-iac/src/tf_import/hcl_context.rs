//! Terraform `variable`, `locals`, and `data` HCL block extraction & resolution (`CORE-P2-2`).

use std::collections::BTreeMap;

use p2a_security_core::Redactor;
use serde_json::{json, Value};

use crate::descriptors::{by_tf_type, ResourceKindClass};
use crate::hcl_validate::ParsedHclBlock;
use crate::model_helpers::{build_imported_container, build_imported_node, ImportedElementInput};
use crate::node_args::imported_node_spec;

use super::builder::TfImportBuilder;
use super::state::ParsedTfResource;

/// Extracted HCL `variable` defaults and `locals` expressions for offline reference resolution.
#[derive(Debug, Default)]
pub(super) struct TfHclContext {
    pub(super) variables: BTreeMap<String, String>,
    pub(super) locals: BTreeMap<String, String>,
    /// Maps `local.<name>` -> referenced target address (e.g. `module.vpc.vpc_id` or `aws_vpc.main`).
    pub(super) local_aliases: BTreeMap<String, String>,
}

/// Extracted `module` block ready for registration and reference wiring.
pub(super) struct ParsedTfModule {
    pub(super) addr: String,
    pub(super) name: String,
    pub(super) source: String,
    pub(super) attrs: BTreeMap<String, String>,
    pub(super) body: String,
}

pub(super) fn extract_hcl_context(blocks: &[ParsedHclBlock]) -> TfHclContext {
    let mut ctx = TfHclContext::default();
    for b in blocks {
        if b.block_type == "variable" && !b.labels.is_empty() {
            let vname = b.labels[0].clone();
            if let Some(def) = b.attributes.get("default") {
                ctx.variables.insert(vname, strip_quotes(def));
            }
        }
    }
    for b in blocks {
        if b.block_type == "locals" {
            for (k, v) in &b.attributes {
                let resolved = resolve_var_refs(v, &ctx.variables);
                ctx.locals.insert(k.clone(), strip_quotes(&resolved));
                ctx.local_aliases.insert(format!("local.{k}"), resolved);
            }
        }
    }
    ctx
}

pub(super) fn strip_quotes(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn resolve_var_refs(raw: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = raw.trim().to_string();
    for (k, v) in vars {
        let interp = format!("${{var.{k}}}");
        if out.contains(&interp) {
            out = out.replace(&interp, v);
        }
        let bare = format!("var.{k}");
        if strip_quotes(&out) == bare {
            out = v.clone();
        }
    }
    out
}

pub(super) fn resolve_attrs_with_context(
    attrs: &BTreeMap<String, String>,
    ctx: &TfHclContext,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in attrs {
        let mut resolved = resolve_var_refs(v, &ctx.variables);
        for (lk, lv) in &ctx.locals {
            let interp = format!("${{local.{lk}}}");
            if resolved.contains(&interp) {
                resolved = resolved.replace(&interp, lv);
            }
            if strip_quotes(&resolved) == format!("local.{lk}") {
                resolved = lv.clone();
            }
        }
        out.insert(k.clone(), resolved);
    }
    out
}

pub(super) fn expand_body_with_aliases(body: &str, ctx: &TfHclContext) -> String {
    let mut expanded = body.to_string();
    for (local_key, target_expr) in &ctx.local_aliases {
        if expanded.contains(local_key) {
            expanded.push('\n');
            expanded.push_str(target_expr);
        }
    }
    expanded
}

pub(super) fn redacted_iac_variables(
    vars: &BTreeMap<String, String>,
    redactor: &Redactor,
) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for (k, v) in vars {
        let lower = k.to_ascii_lowercase();
        if lower.contains("secret") || lower.contains("password") || lower.contains("token") {
            out.insert(k.clone(), json!("REDACTED"));
        } else {
            let (safe, _) = redactor.redact_text(v);
            out.insert(k.clone(), json!(safe));
        }
    }
    out
}

pub(super) fn is_utility_data_source(dtype: &str) -> bool {
    by_tf_type(dtype).is_some_and(|d| d.role == ResourceKindClass::UtilityDataSource)
}

pub(super) fn data_source_mapping(dtype: &str, body: &str) -> Option<super::mapping::TfMapping> {
    if let Some(m) = super::mapping::map_terraform_resource_type(dtype, body) {
        return Some(m);
    }
    let desc = by_tf_type(dtype).filter(|d| d.tf_data_importable)?;
    imported_node_spec(desc).map(super::mapping::TfMapping::Node)
}

pub(super) fn register_data_source(
    res: &ParsedTfResource,
    stable_id: String,
    builder: &mut TfImportBuilder,
) {
    if is_utility_data_source(&res.rtype) {
        return;
    }
    let mut metadata =
        super::builder::build_tf_metadata(&res.addr, &res.rtype, &res.attrs, &builder.redactor);
    metadata.insert("terraform_block".to_string(), json!("data"));
    metadata.insert("reference_only".to_string(), json!(true));
    if let Some(mapped) = data_source_mapping(&res.rtype, &res.body) {
        let input = ImportedElementInput {
            id: stable_id.clone(),
            label: &res.rname,
            resource_type: &res.rtype,
            metadata,
            aws_ref: None,
        };
        match mapped {
            super::mapping::TfMapping::Container(ckind) => {
                builder.container_ids.insert(stable_id);
                builder
                    .containers
                    .push(build_imported_container(ckind, input));
            }
            super::mapping::TfMapping::Node(spec) => {
                builder.nodes.push(build_imported_node(spec, input));
            }
        }
    }
}

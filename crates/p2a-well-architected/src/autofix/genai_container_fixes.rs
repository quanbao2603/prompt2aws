//! Evidence-gated Auto-Fix proposals for GenAI (`SEC-BEDROCK-GUARDRAILS-001`,
//! `OPS-BEDROCK-LOGGING-001`). Never fabricates ARNs, secrets, or nodes.

use p2a_catalog::CatalogRegistry;
use p2a_schema::patch::TopologyOperation;
use p2a_schema::{ArchitectureDocument, ArchitecturePage, Edge, EdgeDirection, EdgeRelation, Node};
use serde_json::json;

use crate::autofix::{
    collect_page_entity_ids, merge_node_metadata_op, next_unique_id, AutoFixContext, AutoFixPlan,
};
use crate::error::WellArchitectedError;
use crate::model::{ArchitectureFinding, FindingStatus};
use crate::rules::helpers::{
    doc_policy_str, is_bedrock_guardrail_node, is_log_destination_node, is_log_group,
    is_real_identifier, is_s3, meta_str,
};
use crate::rules::operational_excellence::is_bedrock_log_edge_target;

pub(crate) fn find_page_for_node<'a>(
    doc: &'a ArchitectureDocument,
    node_id: &str,
) -> Option<&'a ArchitecturePage> {
    doc.pages
        .iter()
        .find(|p| p.topology.nodes.iter().any(|n| n.id == node_id))
}

pub(crate) fn has_edge_between(page: &ArchitecturePage, a: &str, b: &str) -> bool {
    page.topology
        .edges
        .iter()
        .any(|e| (e.from == a && e.to == b) || (e.from == b && e.to == a))
}

pub(crate) fn build_edge_op(
    page: &ArchitecturePage,
    prefix: &str,
    from: &str,
    to: &str,
    relation: EdgeRelation,
    label: &str,
) -> TopologyOperation {
    let mut existing_ids = collect_page_entity_ids(page);
    let edge_id = next_unique_id(prefix, &mut existing_ids);
    TopologyOperation::AddEdge {
        edge: Edge {
            id: edge_id,
            from: from.to_string(),
            to: to.to_string(),
            label: Some(label.to_string()),
            description: None,
            direction: EdgeDirection::OneWay,
            relation: Some(relation),
            style: None,
            iac_dependency: Some(true),
            simulation_action: None,
        },
    }
}

pub(crate) fn iac_attr_ref(node: &Node, attr: &str) -> Option<String> {
    node.iac
        .as_ref()
        .and_then(|i| match (&i.resource_type, &i.resource_name) {
            (Some(rt), Some(rn)) if !rt.trim().is_empty() && !rn.trim().is_empty() => {
                Some(format!("{rt}.{rn}.{attr}"))
            }
            _ => None,
        })
}

fn resolve_guardrail_evidence<'a>(
    doc: &'a ArchitectureDocument,
    page: &'a ArchitecturePage,
    node: &'a Node,
    catalog: &CatalogRegistry,
) -> Option<(String, Option<&'a Node>)> {
    if node.metadata.contains_key("guardrail_placeholder") {
        return None;
    }
    if let Some(id) = meta_str(&node.metadata, &["selected_guardrail_id"])
        .map(str::trim)
        .filter(|s| is_real_identifier(s))
    {
        return Some((id.to_string(), None));
    }
    if let Some(id) = doc_policy_str(doc, &["bedrock_guardrail_id", "selected_guardrail_id"])
        .map(str::trim)
        .filter(|s| is_real_identifier(s))
    {
        return Some((id.to_string(), None));
    }
    let connected = page.topology.nodes.iter().find(|g| {
        is_bedrock_guardrail_node(g, catalog)
            && !g.metadata.contains_key("guardrail_placeholder")
            && has_edge_between(page, &node.id, &g.id)
    });
    let target = connected.or_else(|| {
        page.topology.nodes.iter().find(|g| {
            is_bedrock_guardrail_node(g, catalog)
                && !g.metadata.contains_key("guardrail_placeholder")
        })
    })?;
    let gr_ref = target
        .aws_ref
        .as_ref()
        .and_then(|r| r.arn.as_deref())
        .map(str::trim)
        .filter(|s| is_real_identifier(s))
        .map(str::to_string)
        .or_else(|| {
            meta_str(&target.metadata, &["guardrail_id", "bedrock_guardrail_id"])
                .map(str::trim)
                .filter(|s| is_real_identifier(s))
                .map(str::to_string)
        })
        .or_else(|| iac_attr_ref(target, "guardrail_id"))
        .unwrap_or_else(|| target.id.clone());
    Some((gr_ref, Some(target)))
}

pub(crate) fn can_fix_bedrock_guardrails(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    node: &Node,
    catalog: &CatalogRegistry,
) -> bool {
    matches!(finding.status, FindingStatus::Open | FindingStatus::Unknown)
        && find_page_for_node(doc, &node.id)
            .is_some_and(|page| resolve_guardrail_evidence(doc, page, node, catalog).is_some())
}

pub(crate) fn fix_bedrock_guardrails(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let (gr_ref, opt_gr_node) = resolve_guardrail_evidence(ctx.doc, page, node, ctx.catalog).ok_or_else(|| {
        WellArchitectedError::InvalidInput {
            reason: "no existing Bedrock Guardrail node or selected_guardrail_id found; refusing to fabricate guardrail".to_string(),
        }
    })?;

    let mut ops = vec![merge_node_metadata_op(
        node,
        &[
            ("guardrail_id", json!(gr_ref)),
            ("guardrails_enabled", json!(true)),
        ],
    )];
    if let Some(gr_node) = opt_gr_node {
        if !has_edge_between(page, &node.id, &gr_node.id) {
            ops.push(build_edge_op(
                page,
                "edge_bedrock_guardrail",
                &node.id,
                &gr_node.id,
                EdgeRelation::Auth,
                "Guardrail",
            ));
        }
    }

    Ok(ctx.build_plan(
        &page.id,
        format!("Attach existing Bedrock Guardrail '{gr_ref}' to '{}'", node.label),
        "Binds an existing verified Bedrock Guardrail identifier to the Bedrock workload without fabricating policies or ARNs.".to_string(),
        ops,
    ))
}

fn log_destination_ref(dest: &Node, catalog: &CatalogRegistry) -> String {
    dest.aws_ref
        .as_ref()
        .and_then(|r| r.arn.as_deref())
        .map(str::trim)
        .filter(|s| is_real_identifier(s))
        .map(str::to_string)
        .or_else(|| {
            meta_str(&dest.metadata, &["log_group_name", "bucket_name", "arn"])
                .map(str::trim)
                .filter(|s| is_real_identifier(s))
                .map(str::to_string)
        })
        .or_else(|| {
            let attr = if is_s3(dest, catalog) {
                "bucket"
            } else {
                "name"
            };
            iac_attr_ref(dest, attr)
        })
        .unwrap_or_else(|| dest.id.clone())
}

fn resolve_bedrock_log_evidence<'a>(
    doc: &'a ArchitectureDocument,
    page: &'a ArchitecturePage,
    node: &'a Node,
    catalog: &CatalogRegistry,
) -> Option<(String, Option<&'a Node>)> {
    if let Some(sel_id) = meta_str(&node.metadata, &["selected_log_destination_id"]).or_else(|| {
        doc_policy_str(
            doc,
            &["bedrock_log_destination_id", "selected_log_destination_id"],
        )
    }) {
        if let Some(dest) = page
            .topology
            .nodes
            .iter()
            .find(|n| n.id == sel_id && is_log_destination_node(n, catalog))
        {
            return Some((log_destination_ref(dest, catalog), Some(dest)));
        }
    }
    if let Some(dest_str) = meta_str(
        &node.metadata,
        &["selected_log_destination_arn", "policy_log_group_name"],
    )
    .map(str::trim)
    .filter(|s| is_real_identifier(s))
    {
        return Some((dest_str.to_string(), None));
    }
    let connected = page.topology.edges.iter().find_map(|e| {
        let peer_id = if e.from == node.id {
            e.to.as_str()
        } else if e.to == node.id {
            e.from.as_str()
        } else {
            return None;
        };
        page.topology
            .nodes
            .iter()
            .find(|n| n.id == peer_id && is_bedrock_log_edge_target(e, n, catalog))
    });
    if let Some(dest) = connected {
        return Some((log_destination_ref(dest, catalog), Some(dest)));
    }
    let page_log = page.topology.nodes.iter().find(|n| {
        is_log_group(n, catalog)
            || (is_s3(n, catalog) && {
                let hay = format!(
                    "{} {} {}",
                    n.id,
                    n.label,
                    n.subtitle.as_deref().unwrap_or_default()
                )
                .to_ascii_lowercase();
                hay.contains("log") || hay.contains("audit")
            })
    })?;
    Some((log_destination_ref(page_log, catalog), Some(page_log)))
}

pub(crate) fn can_fix_bedrock_logging(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    node: &Node,
    catalog: &CatalogRegistry,
) -> bool {
    matches!(finding.status, FindingStatus::Open | FindingStatus::Unknown)
        && find_page_for_node(doc, &node.id)
            .is_some_and(|page| resolve_bedrock_log_evidence(doc, page, node, catalog).is_some())
}

pub(crate) fn fix_bedrock_logging(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let (dest_ref, opt_dest) = resolve_bedrock_log_evidence(ctx.doc, page, node, ctx.catalog).ok_or_else(|| {
        WellArchitectedError::InvalidInput {
            reason: "no existing CloudWatch Log Group or S3 logging destination found; refusing to fabricate destination".to_string(),
        }
    })?;

    let mut ops = vec![merge_node_metadata_op(
        node,
        &[
            ("invocation_logging_enabled", json!(true)),
            ("logging_destination", json!(dest_ref)),
        ],
    )];
    if let Some(dest) = opt_dest {
        if !has_edge_between(page, &node.id, &dest.id) {
            ops.push(build_edge_op(
                page,
                "edge_bedrock_logging",
                &node.id,
                &dest.id,
                EdgeRelation::Monitoring,
                "Invocation Logs",
            ));
        }
    }

    Ok(ctx.build_plan(
        &page.id,
        format!("Connect Bedrock '{}' logging to '{dest_ref}'", node.label),
        "Enables model invocation logging against an existing CloudWatch Logs or S3 destination without fabricating buckets or log groups.".to_string(),
        ops,
    ))
}

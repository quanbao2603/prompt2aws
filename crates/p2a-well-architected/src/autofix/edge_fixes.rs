//! Evidence-gated Auto-Fix proposals for Edge (`REL-APIGW-THROTTLING-001`,
//! `SEC-CLOUDFRONT-OAC-001`, `SEC-CLOUDFRONT-WAF-001`). Never fabricates ARNs, WAFs, or defaults.

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitectureDocument, ArchitecturePage, EdgeRelation, Node};
use serde_json::{json, Value};

use crate::autofix::genai_container_fixes::{
    build_edge_op, find_page_for_node, has_edge_between, iac_attr_ref,
};
use crate::autofix::{merge_node_metadata_op, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{ArchitectureFinding, FindingStatus};
use crate::rules::helpers::{
    doc_policy_str, is_cloudfront_oac_node, is_real_identifier, meta_bool, meta_str,
};
use crate::rules::reliability::edge_containers::policy_apigw_throttling_limits;
use crate::rules::security::edge::{cloudfront_s3_targets, connected_waf_nodes};

pub(crate) fn can_fix_apigw_throttling(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    node: &Node,
) -> bool {
    matches!(finding.status, FindingStatus::Open | FindingStatus::Unknown)
        && policy_apigw_throttling_limits(doc, node).is_some()
}

pub(crate) fn fix_apigw_throttling(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let (rate, burst) = policy_apigw_throttling_limits(ctx.doc, node).ok_or_else(|| {
        WellArchitectedError::InvalidInput {
            reason: "no policy-specified throttling_rate_limit and throttling_burst_limit found; refusing to invent defaults".to_string(),
        }
    })?;
    let rate_val: Value = if rate.fract() == 0.0 && rate >= 0.0 && rate <= (u64::MAX as f64) {
        json!(rate as u64)
    } else {
        json!(rate)
    };
    let op = merge_node_metadata_op(
        node,
        &[
            ("throttling_rate_limit", rate_val),
            ("throttling_burst_limit", json!(burst)),
            ("throttling_enabled", json!(true)),
        ],
    );
    Ok(ctx.build_plan(
        &page.id,
        format!(
            "Apply policy throttling ({rate} rps / {burst} burst) on API Gateway '{}'",
            node.label
        ),
        "Applies explicit policy-configured stage throttling rate and burst limits without inventing generic thresholds.".to_string(),
        vec![op],
    ))
}

fn s3_has_bucket_posture_evidence(s3: &Node) -> bool {
    meta_bool(
        &s3.metadata,
        &["public_access_block", "block_public_access"],
    )
    .is_some()
        || meta_bool(
            &s3.metadata,
            &["oac_bucket_policy", "cloudfront_oac_policy_verified"],
        ) == Some(true)
        || meta_str(&s3.metadata, &["bucket_policy_principal", "bucket_policy"])
            .is_some_and(|p| p.to_ascii_lowercase().contains("cloudfront.amazonaws.com"))
}

fn resolve_oac_evidence<'a>(
    doc: &'a ArchitectureDocument,
    page: &'a ArchitecturePage,
    cf: &'a Node,
    catalog: &CatalogRegistry,
) -> Option<(String, Option<&'a Node>)> {
    if let Some(existing) = meta_str(
        &cf.metadata,
        &[
            "origin_access_control",
            "origin_access_control_id",
            "oac_id",
        ],
    )
    .map(str::trim)
    .filter(|s| is_real_identifier(s))
    {
        return Some((existing.to_string(), None));
    }
    if let Some(sel) = meta_str(&cf.metadata, &["selected_oac_id", "policy_oac_id"])
        .or_else(|| doc_policy_str(doc, &["cloudfront_oac_id", "selected_oac_id"]))
        .map(str::trim)
        .filter(|s| is_real_identifier(s))
    {
        return Some((sel.to_string(), None));
    }
    let oac_node = page
        .topology
        .nodes
        .iter()
        .find(|n| is_cloudfront_oac_node(n, catalog) && has_edge_between(page, &cf.id, &n.id))
        .or_else(|| {
            page.topology
                .nodes
                .iter()
                .find(|n| is_cloudfront_oac_node(n, catalog))
        })?;
    let oac_ref = oac_node
        .aws_ref
        .as_ref()
        .and_then(|r| r.arn.as_deref())
        .map(str::trim)
        .filter(|s| is_real_identifier(s))
        .map(str::to_string)
        .or_else(|| {
            meta_str(
                &oac_node.metadata,
                &[
                    "origin_access_control",
                    "origin_access_control_id",
                    "oac_id",
                ],
            )
            .map(str::trim)
            .filter(|s| is_real_identifier(s))
            .map(str::to_string)
        })
        .or_else(|| iac_attr_ref(oac_node, "id"))
        .unwrap_or_else(|| oac_node.id.clone());
    Some((oac_ref, Some(oac_node)))
}

pub(crate) fn can_fix_cloudfront_oac(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    cf: &Node,
    catalog: &CatalogRegistry,
) -> bool {
    if !matches!(finding.status, FindingStatus::Open | FindingStatus::Unknown) {
        return false;
    }
    let Some(page) = find_page_for_node(doc, &cf.id) else {
        return false;
    };
    let by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let s3_targets = cloudfront_s3_targets(page, cf, &by_id, catalog);
    !s3_targets.is_empty()
        && s3_targets.iter().all(|s| s3_has_bucket_posture_evidence(s))
        && resolve_oac_evidence(doc, page, cf, catalog).is_some()
}

pub(crate) fn fix_cloudfront_oac(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, cf) = ctx.target_node()?;
    let by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let s3_targets = cloudfront_s3_targets(page, cf, &by_id, ctx.catalog);
    if s3_targets.is_empty() || !s3_targets.iter().all(|s| s3_has_bucket_posture_evidence(s)) {
        return Err(WellArchitectedError::InvalidInput {
            reason:
                "CloudFront->S3 target bucket posture evidence is missing; refusing blind OAC patch"
                    .to_string(),
        });
    }
    let (oac_ref, opt_oac_node) = resolve_oac_evidence(ctx.doc, page, cf, ctx.catalog).ok_or_else(|| {
        WellArchitectedError::InvalidInput {
            reason: "no existing CloudFront OAC resource or selected_oac_id found; refusing to invent OAC".to_string(),
        }
    })?;

    let mut ops = vec![merge_node_metadata_op(
        cf,
        &[
            ("origin_access_control", json!(oac_ref)),
            ("oac_enabled", json!(true)),
        ],
    )];
    for s3 in s3_targets {
        if meta_bool(
            &s3.metadata,
            &["public_access_block", "block_public_access"],
        ) == Some(false)
        {
            let mut updates = vec![("public_access_block", json!(true))];
            if s3.metadata.contains_key("block_public_access") {
                updates.push(("block_public_access", json!(true)));
            }
            ops.push(merge_node_metadata_op(s3, &updates));
        }
    }
    if let Some(oac_node) = opt_oac_node {
        if !has_edge_between(page, &cf.id, &oac_node.id) {
            ops.push(build_edge_op(
                page,
                "edge_cloudfront_oac",
                &cf.id,
                &oac_node.id,
                EdgeRelation::Auth,
                "OAC",
            ));
        }
    }

    Ok(ctx.build_plan(
        &page.id,
        format!("Attach CloudFront OAC '{oac_ref}' to '{}'", cf.label),
        "Applies verified CloudFront Origin Access Control and ensures connected S3 Block Public Access without inventing IDs.".to_string(),
        ops,
    ))
}

fn find_connected_waf<'a>(
    page: &'a ArchitecturePage,
    cf: &Node,
    catalog: &CatalogRegistry,
) -> Option<&'a Node> {
    let by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    connected_waf_nodes(page, cf, &by_id, catalog)
        .into_iter()
        .next()
}

pub(crate) fn can_fix_cloudfront_waf(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    cf: &Node,
    catalog: &CatalogRegistry,
) -> bool {
    matches!(finding.status, FindingStatus::Open | FindingStatus::Unknown)
        && find_page_for_node(doc, &cf.id)
            .is_some_and(|page| find_connected_waf(page, cf, catalog).is_some())
}

pub(crate) fn fix_cloudfront_waf(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, cf) = ctx.target_node()?;
    let waf_node = find_connected_waf(page, cf, ctx.catalog).ok_or_else(|| WellArchitectedError::InvalidInput {
        reason: "no existing AWS WAF node is connected to CloudFront via a graph edge; refusing to fabricate WebACL".to_string(),
    })?;
    let web_acl_ref = waf_node
        .aws_ref
        .as_ref()
        .and_then(|r| r.arn.as_deref())
        .map(str::trim)
        .filter(|s| is_real_identifier(s))
        .map(str::to_string)
        .or_else(|| {
            meta_str(&waf_node.metadata, &["waf_web_acl_id", "web_acl_id", "arn"])
                .map(str::trim)
                .filter(|s| is_real_identifier(s))
                .map(str::to_string)
        })
        .or_else(|| iac_attr_ref(waf_node, "arn"))
        .unwrap_or_else(|| waf_node.id.clone());

    let op = merge_node_metadata_op(
        cf,
        &[
            ("waf_web_acl_id", json!(web_acl_ref)),
            ("waf_enabled", json!(true)),
        ],
    );

    Ok(ctx.build_plan(
        &page.id,
        format!(
            "Associate connected WAF '{web_acl_ref}' with CloudFront '{}'",
            cf.label
        ),
        "Binds the graph-connected AWS WAF WebACL reference to the CloudFront distribution without fabricating ARNs or WAF nodes.".to_string(),
        vec![op],
    ))
}

//! Deterministic field-level drift comparison between a Diagram and an external SourceGraph (§6 C6).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::ArchitectureDocument;
use sha2::{Digest, Sha256};

use crate::error::DriftError;
use crate::model::{
    ArchitectureSourceKind, DriftItem, DriftKind, DriftReport, FieldDiff, NormalizedResource,
    SourceGraph, SourceOfTruthPolicy,
};
use crate::normalize::normalize_document_to_source_graph;

/// Compares a canonical Diagram against an external `SourceGraph` (Terraform, CloudFormation, CDK, AWS Account, or MiniStack).
///
/// Missing resources are marked `RemovedFromSource` with `stale_candidate = true` (NEVER auto-deleted).
pub fn compare_diagram_with_source(
    diagram_doc: &ArchitectureDocument,
    source_graph: &SourceGraph,
    policy: SourceOfTruthPolicy,
) -> Result<DriftReport, DriftError> {
    let diagram_graph = normalize_document_to_source_graph(
        diagram_doc,
        ArchitectureSourceKind::Diagram,
        &diagram_doc.meta.id,
        &source_graph.observed_at,
    )?;

    let diag_map: BTreeMap<&str, &NormalizedResource> = diagram_graph
        .resources
        .iter()
        .map(|r| (r.identity_key.as_str(), r))
        .collect();
    let src_map: BTreeMap<&str, &NormalizedResource> = source_graph
        .resources
        .iter()
        .map(|r| (r.identity_key.as_str(), r))
        .collect();

    let mut all_keys: BTreeSet<&str> = BTreeSet::new();
    for k in diag_map.keys() {
        all_keys.insert(*k);
    }
    for k in src_map.keys() {
        all_keys.insert(*k);
    }

    let mut items = Vec::new();
    let mut stale_candidates = Vec::new();
    let mut in_sync_count = 0usize;

    for key in all_keys {
        match (diag_map.get(key), src_map.get(key)) {
            (None, Some(src)) => {
                items.push(DriftItem {
                    identity_key: key.to_string(),
                    element_id: src.element_id.clone(),
                    resource_type: src.resource_type.clone(),
                    kind: DriftKind::AddedInSource,
                    severity: "medium".to_string(),
                    stale_candidate: false,
                    field_diffs: vec![FieldDiff {
                        field: "resource".to_string(),
                        diagram_value: None,
                        source_value: Some(format!("{} ({})", src.label, src.resource_type)),
                    }],
                    recommended_action: match policy {
                        SourceOfTruthPolicy::DiagramFirst => {
                            "Review extra source resource or propose Diagram -> IaC removal"
                                .to_string()
                        }
                        _ => "Propose adding resource to diagram via approval-gated TopologyPatch"
                            .to_string(),
                    },
                    requires_approval: true,
                });
            }
            (Some(diag), None) => {
                stale_candidates.push(diag.element_id.clone());
                items.push(DriftItem {
                    identity_key: key.to_string(),
                    element_id: diag.element_id.clone(),
                    resource_type: diag.resource_type.clone(),
                    kind: DriftKind::RemovedFromSource,
                    severity: "high".to_string(),
                    stale_candidate: true,
                    field_diffs: vec![FieldDiff {
                        field: "resource".to_string(),
                        diagram_value: Some(format!("{} ({})", diag.label, diag.resource_type)),
                        source_value: None,
                    }],
                    recommended_action:
                        "Marked as stale_candidate (never auto-deleted); confirm removal or propose adding to IaC"
                            .to_string(),
                    requires_approval: true,
                });
            }
            (Some(diag), Some(src)) => {
                let mut diffs = Vec::new();
                if diag.resource_type != src.resource_type {
                    diffs.push(FieldDiff {
                        field: "resource_type".to_string(),
                        diagram_value: Some(diag.resource_type.clone()),
                        source_value: Some(src.resource_type.clone()),
                    });
                }
                let mut prop_keys: BTreeSet<&str> = BTreeSet::new();
                for k in diag.properties.keys() {
                    prop_keys.insert(k.as_str());
                }
                for k in src.properties.keys() {
                    prop_keys.insert(k.as_str());
                }
                for pk in prop_keys {
                    let dv = diag.properties.get(pk).map(|v| v.to_string());
                    let sv = src.properties.get(pk).map(|v| v.to_string());
                    if dv != sv {
                        diffs.push(FieldDiff {
                            field: pk.to_string(),
                            diagram_value: dv,
                            source_value: sv,
                        });
                    }
                }

                if diffs.is_empty() {
                    in_sync_count += 1;
                } else {
                    let kind = match policy {
                        SourceOfTruthPolicy::DiagramFirst => DriftKind::ChangedInDiagram,
                        SourceOfTruthPolicy::TerraformFirst
                        | SourceOfTruthPolicy::CloudAccountFirst => DriftKind::ChangedInSource,
                        SourceOfTruthPolicy::ManualApprovalMerge => DriftKind::Conflict,
                    };
                    let severity = if diffs.iter().any(|d| {
                        matches!(
                            d.field.as_str(),
                            "storage_encrypted"
                                | "public_access_block"
                                | "publicly_accessible"
                                | "multi_az"
                                | "guardrail_id"
                                | "guardrails_enabled"
                                | "invocation_logging_enabled"
                                | "authorizer_type"
                                | "throttling_rate_limit"
                                | "throttling_burst_limit"
                                | "origin_access_control"
                                | "oac_enabled"
                                | "oac_bucket_policy"
                                | "waf_web_acl_id"
                                | "waf_enabled"
                                | "az_count"
                        )
                    }) {
                        "high".to_string()
                    } else {
                        "medium".to_string()
                    };
                    items.push(DriftItem {
                        identity_key: key.to_string(),
                        element_id: diag.element_id.clone(),
                        resource_type: diag.resource_type.clone(),
                        kind,
                        severity,
                        stale_candidate: false,
                        field_diffs: diffs,
                        recommended_action:
                            "Review field-level diff and approve directional sync proposal"
                                .to_string(),
                        requires_approval: true,
                    });
                }
            }
            (None, None) => {}
        }
    }

    let mut hasher = Sha256::new();
    hasher.update(diagram_graph.provenance.source_fingerprint.as_bytes());
    hasher.update(b"|");
    hasher.update(source_graph.provenance.source_fingerprint.as_bytes());
    let rid = format!("drift_{}", &hex::encode(hasher.finalize())[..12]);

    let requires_approval = !items.is_empty();
    Ok(DriftReport {
        report_id: rid,
        policy,
        diagram_id: diagram_doc.meta.id.clone(),
        diagram_revision: diagram_doc.document_revision,
        diagram_topology_fingerprint: diagram_graph.provenance.source_fingerprint,
        source_kind: source_graph.source_kind,
        source_id: source_graph.source_id.clone(),
        source_fingerprint: source_graph.provenance.source_fingerprint.clone(),
        items,
        stale_candidates,
        in_sync_count,
        requires_approval,
    })
}

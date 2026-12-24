//! Deterministic field-level drift comparison between a Diagram and an external SourceGraph (§6 C6).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::ArchitectureDocument;
use sha2::{Digest, Sha256};

use crate::error::DriftError;
use crate::model::{
    ArchitectureSourceKind, DriftItem, DriftKind, DriftMatchSuggestion, DriftReport, FieldDiff,
    NormalizedResource, SourceGraph, SourceOfTruthPolicy,
};
use crate::normalize::normalize_document_to_source_graph;
use crate::semantic_fields::is_high_severity_semantic_field;

fn normalize_canonical_resource_key(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "aws_alb" | "application_load_balancer" | "alb" => "aws_lb".to_string(),
        "aws_sfn_state_machine" => "aws_stepfunctions_state_machine".to_string(),
        "aws_api_gateway_rest_api" => "aws_apigatewayv2_api".to_string(),
        "aws_rds_cluster" | "rds" | "aurora" => "aws_db_instance".to_string(),
        "aws_ecs_cluster" | "ecs" | "fargate" => "aws_ecs_service".to_string(),
        "aws_elasticache_replication_group" => "aws_elasticache_cluster".to_string(),
        "vpc" => "aws_vpc".to_string(),
        "public_subnet" | "private_subnet" | "subnet" => "aws_subnet".to_string(),
        "security_group" | "sg" => "aws_security_group".to_string(),
        other if other.starts_with("aws_") => other.to_string(),
        other => p2a_iac::infer_terraform_resource_by_slug(other)
            .map(str::to_string)
            .unwrap_or_else(|| other.to_string()),
    }
}

fn token_set(res: &NormalizedResource) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let haystacks = [
        Some(res.label.as_str()),
        Some(res.element_id.as_str()),
        res.terraform_address.as_deref(),
    ];
    for text in haystacks.into_iter().flatten() {
        let mut current = String::new();
        for ch in text.chars() {
            if ch.is_ascii_alphanumeric() {
                current.push(ch.to_ascii_lowercase());
            } else if !current.is_empty() {
                tokens.insert(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            tokens.insert(current);
        }
    }
    tokens.remove("aws");
    tokens.remove("tf");
    tokens.remove("id");
    tokens
}

fn compute_suggested_matches(
    unmatched_diag: &[&NormalizedResource],
    unmatched_src: &[&NormalizedResource],
) -> Vec<DriftMatchSuggestion> {
    if unmatched_diag.is_empty() || unmatched_src.is_empty() {
        return Vec::new();
    }
    let mut src_by_type: BTreeMap<(bool, String), Vec<&NormalizedResource>> = BTreeMap::new();
    let mut diag_by_type: BTreeMap<(bool, String), Vec<&NormalizedResource>> = BTreeMap::new();
    for src in unmatched_src {
        src_by_type
            .entry((
                src.is_container,
                normalize_canonical_resource_key(&src.resource_type),
            ))
            .or_default()
            .push(*src);
    }
    for diag in unmatched_diag {
        diag_by_type
            .entry((
                diag.is_container,
                normalize_canonical_resource_key(&diag.resource_type),
            ))
            .or_default()
            .push(*diag);
    }

    struct Candidate<'a> {
        src: &'a NormalizedResource,
        diag: &'a NormalizedResource,
        canonical_key: String,
        score: usize,
        unique_pair: bool,
    }

    let mut candidates: Vec<Candidate<'_>> = Vec::new();
    for ((is_container, canonical_key), src_list) in &src_by_type {
        let Some(diag_list) = diag_by_type.get(&(*is_container, canonical_key.clone())) else {
            continue;
        };
        let unique_pair = src_list.len() == 1 && diag_list.len() == 1;
        for src in src_list {
            let src_tokens = token_set(src);
            for diag in diag_list {
                let diag_tokens = token_set(diag);
                let score = src_tokens.intersection(&diag_tokens).count();
                if unique_pair || score > 0 {
                    candidates.push(Candidate {
                        src,
                        diag,
                        canonical_key: canonical_key.clone(),
                        score,
                        unique_pair,
                    });
                }
            }
        }
    }

    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.unique_pair.cmp(&a.unique_pair))
            .then_with(|| a.src.identity_key.cmp(&b.src.identity_key))
            .then_with(|| a.diag.element_id.cmp(&b.diag.element_id))
    });

    let mut used_src: BTreeSet<&str> = BTreeSet::new();
    let mut used_diag: BTreeSet<&str> = BTreeSet::new();
    let mut suggestions = Vec::new();
    for cand in candidates {
        if used_src.contains(cand.src.identity_key.as_str())
            || used_diag.contains(cand.diag.element_id.as_str())
        {
            continue;
        }
        used_src.insert(cand.src.identity_key.as_str());
        used_diag.insert(cand.diag.element_id.as_str());
        let confidence = if cand.score > 0 || cand.unique_pair {
            "high"
        } else {
            "medium"
        };
        let reason = if cand.score > 0 {
            format!(
                "same {} resource type with matching name tokens ({} shared)",
                cand.canonical_key, cand.score
            )
        } else {
            format!(
                "only unmatched {} on both diagram and source",
                cand.canonical_key
            )
        };
        suggestions.push(DriftMatchSuggestion {
            source_identity_key: cand.src.identity_key.clone(),
            source_element_id: cand.src.element_id.clone(),
            source_resource_type: cand.src.resource_type.clone(),
            source_label: cand.src.label.clone(),
            diagram_element_id: cand.diag.element_id.clone(),
            diagram_identity_key: cand.diag.identity_key.clone(),
            diagram_resource_type: cand.diag.resource_type.clone(),
            diagram_label: cand.diag.label.clone(),
            is_container: cand.src.is_container,
            suggested_terraform_address: cand.src.terraform_address.clone(),
            suggested_arn: cand.src.arn.clone(),
            suggested_cfn_logical_id: cand.src.cfn_logical_id.clone(),
            confidence: confidence.to_string(),
            reason,
        });
    }
    suggestions
}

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
    let mut unmatched_diag: Vec<&NormalizedResource> = Vec::new();
    let mut unmatched_src: Vec<&NormalizedResource> = Vec::new();
    let mut in_sync_count = 0usize;

    for key in all_keys {
        match (diag_map.get(key), src_map.get(key)) {
            (None, Some(src)) => {
                unmatched_src.push(*src);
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
                unmatched_diag.push(*diag);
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
                    let severity = if diffs
                        .iter()
                        .any(|d| is_high_severity_semantic_field(d.field.as_str()))
                    {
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
    let suggested_matches = compute_suggested_matches(&unmatched_diag, &unmatched_src);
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
        suggested_matches,
        in_sync_count,
        requires_approval,
    })
}

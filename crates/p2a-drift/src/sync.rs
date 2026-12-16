//! Approval-gated bi-directional Diagram <-> IaC sync proposal builders (§6 C7 & C8).

use std::collections::BTreeMap;

use p2a_iac::validate_hcl_files;
use p2a_schema::patch::{NodeChanges, PatchActor, PatchSource, TopologyOperation, TopologyPatch};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};
use sha2::{Digest, Sha256};

use crate::error::DriftError;
use crate::model::{
    ArchitectureSourceKind, DiagramToIacProposal, DriftKind, DriftReport, FieldDiff,
    IacPatchOperation, SourceToDiagramProposal,
};
use crate::normalize::normalize_document_to_source_graph;

fn proposal_hash(prefix: &str, a: &str, b: &str) -> String {
    let mut h = Sha256::new();
    h.update(a.as_bytes());
    h.update(b"|");
    h.update(b.as_bytes());
    format!("{prefix}_{}", &hex::encode(h.finalize())[..12])
}

/// Proposes structured Diagram -> IaC HCL patch operations (§6 C7).
///
/// Presentation-only edits (`LayoutPatch`, pin, move, theme, edge route) leave `topology_fingerprint`
/// unchanged and therefore produce `presentation_only_skipped = true` and ZERO IaC diff!
pub fn propose_diagram_to_iac_patch(
    before_doc: &ArchitectureDocument,
    after_doc: &ArchitectureDocument,
) -> Result<DiagramToIacProposal, DriftError> {
    let before_canon = canonicalize_document(before_doc);
    let after_canon = canonicalize_document(after_doc);
    let before_fp =
        fingerprint_topology(&before_canon).map_err(|e| DriftError::FingerprintFailed {
            reason: e.to_string(),
        })?;
    let after_fp =
        fingerprint_topology(&after_canon).map_err(|e| DriftError::FingerprintFailed {
            reason: e.to_string(),
        })?;

    let proposal_id = proposal_hash("iac_prop", &before_fp, &after_fp);

    // CRITICAL INVARIANT (§6 C7): Layout-only edits MUST NOT emit any IaC diff!
    if before_fp == after_fp {
        return Ok(DiagramToIacProposal {
            proposal_id,
            document_id: after_canon.meta.id,
            document_revision: after_canon.document_revision,
            base_topology_fingerprint: before_fp,
            target_topology_fingerprint: after_fp,
            presentation_only_skipped: true,
            operations: Vec::new(),
            proposed_hcl_preview: String::new(),
            validation: None,
            requires_approval: false,
        });
    }

    let before_graph = normalize_document_to_source_graph(
        &before_canon,
        ArchitectureSourceKind::Diagram,
        &before_canon.meta.id,
        "before",
    )?;
    let after_graph = normalize_document_to_source_graph(
        &after_canon,
        ArchitectureSourceKind::Diagram,
        &after_canon.meta.id,
        "after",
    )?;

    let before_map: BTreeMap<_, _> = before_graph
        .resources
        .iter()
        .map(|r| (r.identity_key.as_str(), r))
        .collect();
    let after_map: BTreeMap<_, _> = after_graph
        .resources
        .iter()
        .map(|r| (r.identity_key.as_str(), r))
        .collect();

    let mut operations = Vec::new();
    let mut hcl_preview = String::new();

    for (key, res) in &after_map {
        let inferred_tf_type = if res.resource_type.starts_with("aws_") {
            Some(res.resource_type.clone())
        } else {
            p2a_iac::infer_terraform_resource_by_slug(&res.resource_type).map(str::to_string)
        };
        let Some(tf_type) = inferred_tf_type else {
            let safe_type = res.resource_type.replace(['\r', '\n'], " ");
            hcl_preview.push_str(&format!(
                "# UNMAPPED ({}): resource type '{}' has no canonical Terraform aws_* mapping; skipped\n",
                res.element_id, safe_type
            ));
            continue;
        };
        let tf_addr = res
            .terraform_address
            .clone()
            .unwrap_or_else(|| format!("{tf_type}.{}", res.element_id));

        if let Some(prev) = before_map.get(key) {
            let mut changed = Vec::new();
            for (pk, pv) in &res.properties {
                let prev_val = prev.properties.get(pk).map(|v| v.to_string());
                let next_val = Some(pv.to_string());
                if prev_val != next_val {
                    changed.push(FieldDiff {
                        field: pk.clone(),
                        diagram_value: prev_val,
                        source_value: next_val,
                    });
                }
            }
            if !changed.is_empty() {
                hcl_preview.push_str(&format!("# Update {tf_addr}\n"));
                operations.push(IacPatchOperation::UpdateResourceProperty {
                    terraform_address: tf_addr,
                    element_id: res.element_id.clone(),
                    changed_fields: changed,
                });
            }
        } else {
            let tf_name = res.element_id.replace('-', "_");
            let mut block = format!(
                "resource \"{tf_type}\" \"{tf_name}\" {{\n  tags = {{\n    Name = \"{}\"\n  }}\n}}\n\n",
                res.label.replace('"', "\\\"")
            );
            if !res.properties.is_empty() {
                let mut extra = String::new();
                for (pk, pv) in &res.properties {
                    extra.push_str(&format!("  {pk} = {pv}\n"));
                }
                block = format!(
                    "resource \"{tf_type}\" \"{tf_name}\" {{\n{extra}  tags = {{\n    Name = \"{}\"\n  }}\n}}\n\n",
                    res.label.replace('"', "\\\"")
                );
            }
            hcl_preview.push_str(&block);
            operations.push(IacPatchOperation::AddResource {
                terraform_address: tf_addr,
                resource_type: tf_type,
                element_id: res.element_id.clone(),
                hcl_block: block,
            });
        }
    }

    for (key, prev) in &before_map {
        if !after_map.contains_key(key) {
            let tf_addr = prev
                .terraform_address
                .clone()
                .unwrap_or_else(|| format!("aws_resource.{}", prev.element_id));
            operations.push(IacPatchOperation::MarkResourceRemovedCandidate {
                terraform_address: tf_addr,
                element_id: prev.element_id.clone(),
                note: "Removed in diagram; review before deleting from Terraform state".to_string(),
            });
        }
    }

    let validation = if !hcl_preview.trim().is_empty() {
        let mut files = BTreeMap::new();
        files.insert("proposed_patch.tf".to_string(), hcl_preview.clone());
        Some(validate_hcl_files(&files))
    } else {
        None
    };

    Ok(DiagramToIacProposal {
        proposal_id,
        document_id: after_canon.meta.id,
        document_revision: after_canon.document_revision,
        base_topology_fingerprint: before_fp,
        target_topology_fingerprint: after_fp,
        presentation_only_skipped: false,
        operations,
        proposed_hcl_preview: hcl_preview,
        validation,
        requires_approval: true,
    })
}

/// Proposes an approval-gated IaC/AWS -> Diagram `TopologyPatch` (§6 C8).
///
/// Guarantees:
/// 1. Missing resources (`RemovedFromSource`) are NEVER auto-deleted; they stay in `stale_candidates_preserved`.
/// 2. User-pinned `layout_overrides` are preserved 100% (`layout_pins_preserved = true`).
pub fn propose_source_to_diagram_patch(
    diagram_doc: &ArchitectureDocument,
    source_doc: &ArchitectureDocument,
    drift: &DriftReport,
    actor: PatchActor,
) -> Result<SourceToDiagramProposal, DriftError> {
    let diag_canon = canonicalize_document(diagram_doc);
    let base_fp = fingerprint_topology(&diag_canon).map_err(|e| DriftError::FingerprintFailed {
        reason: e.to_string(),
    })?;
    let target_page_id = diag_canon
        .pages
        .first()
        .map(|p| p.id.clone())
        .unwrap_or_else(|| "page_main".to_string());

    let src_nodes_by_id: BTreeMap<&str, &p2a_schema::Node> = source_doc
        .pages
        .iter()
        .flat_map(|p| p.topology.nodes.iter())
        .map(|n| (n.id.as_str(), n))
        .collect();
    let src_nodes_by_identity: BTreeMap<String, &p2a_schema::Node> = source_doc
        .pages
        .iter()
        .flat_map(|p| p.topology.nodes.iter())
        .map(|n| (crate::normalize::extract_node_identity(n).0, n))
        .collect();
    let diag_nodes_by_id: BTreeMap<&str, &p2a_schema::Node> = diag_canon
        .pages
        .iter()
        .flat_map(|p| p.topology.nodes.iter())
        .map(|n| (n.id.as_str(), n))
        .collect();

    let mut ops = Vec::new();
    let mut stale_candidates_preserved = Vec::new();

    for item in &drift.items {
        let src_node = src_nodes_by_id
            .get(item.element_id.as_str())
            .copied()
            .or_else(|| {
                src_nodes_by_identity
                    .get(item.identity_key.as_str())
                    .copied()
            });
        match item.kind {
            DriftKind::AddedInSource => {
                if let Some(node) = src_node {
                    ops.push(TopologyOperation::AddNode { node: node.clone() });
                }
            }
            DriftKind::ChangedInSource | DriftKind::Conflict => {
                if let Some(src_node) = src_node {
                    let mut merged_meta = diag_nodes_by_id
                        .get(item.element_id.as_str())
                        .map(|n| n.metadata.clone())
                        .unwrap_or_default();
                    for key in crate::normalize::TRACKED_SEMANTIC_FIELDS {
                        merged_meta.remove(*key);
                        for alias in crate::normalize::semantic_aliases_for(key) {
                            merged_meta.remove(*alias);
                        }
                    }
                    merged_meta.extend(crate::normalize::filter_semantic_props(&src_node.metadata));
                    ops.push(TopologyOperation::UpdateNode {
                        id: item.element_id.clone(),
                        changes: NodeChanges {
                            label: None,
                            metadata: Some(merged_meta),
                            ..Default::default()
                        },
                    });
                }
            }
            DriftKind::RemovedFromSource => {
                // CRITICAL INVARIANT (§6 C8): never emit destructive delete automatically!
                stale_candidates_preserved.push(item.element_id.clone());
            }
            DriftKind::ChangedInDiagram | DriftKind::Unknown => {}
        }
    }

    let proposal_id = proposal_hash("diag_prop", &base_fp, &drift.source_fingerprint);
    let patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(diag_canon.document_revision),
        target_page_id,
        base_topology_fingerprint: base_fp.clone(),
        base_full_fingerprint: None,
        summary: format!(
            "Sync {} drift item(s) from {} ({}); {} stale candidate(s) preserved",
            ops.len(),
            drift.source_kind.as_str(),
            drift.source_id,
            stale_candidates_preserved.len()
        ),
        source: PatchSource {
            actor,
            provider: Some("p2a-drift".to_string()),
            request_id: proposal_id.clone(),
        },
        operations: ops,
    };

    Ok(SourceToDiagramProposal {
        proposal_id,
        document_id: diag_canon.meta.id,
        document_revision: diag_canon.document_revision,
        base_topology_fingerprint: base_fp,
        source_kind: drift.source_kind,
        source_id: drift.source_id.clone(),
        topology_patch: patch,
        stale_candidates_preserved,
        layout_pins_preserved: true,
        requires_approval: true,
    })
}

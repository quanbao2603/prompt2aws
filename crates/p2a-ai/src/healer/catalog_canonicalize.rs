//! Pure deterministic `catalog_ref` canonicalization against the active `CatalogRegistry`.

use p2a_catalog::{is_non_aws_external_tool, CatalogRegistry};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::model::{CatalogRef, Node, NodeKind};
use p2a_schema::patch::{NodeChanges, TopologyOperation};
use p2a_schema::{TopologyPatch, AWS_CATALOG_ID};

/// Canonicalizes `catalog_ref` fields on `AddNode` and `UpdateNode` operations inside `patch`
/// against the active `CatalogRegistry` via `CatalogRegistry::resolve_smart_with_subtitle`.
///
/// Fixes hallucinated category names (e.g. `security-identity` vs `security-identity-compliance`),
/// abbreviated slugs (`s3`, `cur`, `sdk`), subtitle-disambiguated resources (`Container image` ->
/// `resource:containers:amazon-elastic-container-registry-image`), and missing `asset` paths prior
/// to `apply_topology_patch` and validation. Pure and deterministic; never invents entries not
/// present in `registry`.
pub fn canonicalize_patch_catalog_refs(patch: &mut TopologyPatch, registry: &CatalogRegistry) {
    for op in &mut patch.operations {
        match op {
            TopologyOperation::AddNode { node } => canonicalize_add_node(node, registry),
            TopologyOperation::UpdateNode { changes, .. } => {
                canonicalize_update_node(changes, registry);
            }
            _ => {}
        }
    }
}

fn canonicalize_add_node(node: &mut Node, registry: &CatalogRegistry) {
    let (entry_id, slug, existing_aliases, existing_hash) = match node.catalog_ref.as_ref() {
        Some(cref) => (
            Some(cref.entry_id.as_str()),
            Some(cref.slug.as_str()),
            cref.aliases.clone(),
            cref.catalog_content_hash.clone(),
        ),
        None => (None, None, Vec::new(), None),
    };
    if matches!(node.kind, NodeKind::Actor | NodeKind::ExternalSystem) {
        if let Some(entry) = registry.resolve_smart_with_subtitle(entry_id, slug, &node.label, None)
        {
            if is_general_icon_entry(entry) {
                node.catalog_ref = Some(build_canonical_catalog_ref(
                    entry,
                    existing_aliases,
                    existing_hash,
                ));
                if let Some(inferred_kind) = inferred_node_kind_for_catalog_entry(entry) {
                    node.kind = inferred_kind;
                }
                return;
            }
        }
        node.catalog_ref = None;
        return;
    }
    let resolved =
        registry.resolve_smart_with_subtitle(entry_id, slug, &node.label, node.subtitle.as_deref());
    if let Some(entry) = resolved {
        node.catalog_ref = Some(build_canonical_catalog_ref(
            entry,
            existing_aliases,
            existing_hash,
        ));
        if let Some(inferred_kind) = inferred_node_kind_for_catalog_entry(entry) {
            node.kind = inferred_kind;
        }
    } else if is_non_aws_external_tool(&node.label) {
        if node.kind != NodeKind::Actor {
            node.kind = NodeKind::ExternalSystem;
        }
        node.catalog_ref = None;
    }
}

fn canonicalize_update_node(changes: &mut NodeChanges, registry: &CatalogRegistry) {
    let label_ref = changes.label.as_deref().unwrap_or("");
    let subtitle_ref = changes.subtitle.as_ref().and_then(|opt| opt.as_deref());
    let non_aws_tool = changes
        .label
        .as_deref()
        .is_some_and(is_non_aws_external_tool);
    if matches!(
        changes.kind,
        Some(NodeKind::Actor | NodeKind::ExternalSystem)
    ) {
        match &mut changes.catalog_ref {
            Some(Some(cref)) => {
                let resolved = registry.resolve_smart_with_subtitle(
                    Some(cref.entry_id.as_str()),
                    Some(cref.slug.as_str()),
                    label_ref,
                    None,
                );
                if let Some(entry) = resolved.filter(|e| is_general_icon_entry(e)) {
                    let aliases = std::mem::take(&mut cref.aliases);
                    let hash = cref.catalog_content_hash.take();
                    *cref = build_canonical_catalog_ref(entry, aliases, hash);
                    if let Some(inferred_kind) = inferred_node_kind_for_catalog_entry(entry) {
                        changes.kind = Some(inferred_kind);
                    }
                } else {
                    changes.catalog_ref = Some(None);
                }
            }
            Some(None) => {}
            None => {
                if changes.label.is_some() {
                    if let Some(entry) =
                        registry.resolve_smart_with_subtitle(None, None, label_ref, None)
                    {
                        if is_general_icon_entry(entry) {
                            changes.catalog_ref =
                                Some(Some(build_canonical_catalog_ref(entry, Vec::new(), None)));
                            if let Some(inferred_kind) = inferred_node_kind_for_catalog_entry(entry)
                            {
                                changes.kind = Some(inferred_kind);
                            }
                            return;
                        }
                    }
                }
                if non_aws_tool {
                    changes.catalog_ref = Some(None);
                }
            }
        }
        return;
    }
    match &mut changes.catalog_ref {
        Some(Some(cref)) => {
            let resolved = registry.resolve_smart_with_subtitle(
                Some(cref.entry_id.as_str()),
                Some(cref.slug.as_str()),
                label_ref,
                subtitle_ref,
            );
            if let Some(entry) = resolved {
                let aliases = std::mem::take(&mut cref.aliases);
                let hash = cref.catalog_content_hash.take();
                *cref = build_canonical_catalog_ref(entry, aliases, hash);
                if let Some(inferred_kind) = inferred_node_kind_for_catalog_entry(entry) {
                    changes.kind = Some(inferred_kind);
                }
            } else if non_aws_tool {
                if changes.kind != Some(NodeKind::Actor) {
                    changes.kind = Some(NodeKind::ExternalSystem);
                }
                changes.catalog_ref = Some(None);
            }
        }
        Some(None) => {
            // Explicit clear requested by patch; do not re-populate.
            if non_aws_tool && changes.kind != Some(NodeKind::Actor) {
                changes.kind = Some(NodeKind::ExternalSystem);
            }
        }
        None => {
            if changes.label.is_some() || subtitle_ref.is_some() {
                if let Some(entry) =
                    registry.resolve_smart_with_subtitle(None, None, label_ref, subtitle_ref)
                {
                    changes.catalog_ref =
                        Some(Some(build_canonical_catalog_ref(entry, Vec::new(), None)));
                    if let Some(inferred_kind) = inferred_node_kind_for_catalog_entry(entry) {
                        changes.kind = Some(inferred_kind);
                    }
                } else if non_aws_tool {
                    if changes.kind != Some(NodeKind::Actor) {
                        changes.kind = Some(NodeKind::ExternalSystem);
                    }
                    changes.catalog_ref = Some(None);
                }
            }
        }
    }
}

fn is_general_icon_entry(entry: &CatalogIconEntry) -> bool {
    entry.category.as_deref() == Some("general-icons") || entry.id.contains(":general-icons:")
}

fn inferred_node_kind_for_catalog_entry(entry: &CatalogIconEntry) -> Option<NodeKind> {
    if entry.id == "resource:containers:amazon-elastic-container-registry-image"
        || entry.slug == "amazon-elastic-container-registry-image"
    {
        Some(NodeKind::Resource)
    } else if entry.id == "resource:general-icons:users" || entry.slug == "users" {
        Some(NodeKind::Actor)
    } else {
        None
    }
}

fn build_canonical_catalog_ref(
    entry: &CatalogIconEntry,
    aliases: Vec<String>,
    catalog_content_hash: Option<String>,
) -> CatalogRef {
    CatalogRef {
        catalog_id: AWS_CATALOG_ID.to_string(),
        entry_id: entry.id.clone(),
        kind: entry.kind,
        category: entry.category.clone(),
        slug: entry.slug.clone(),
        asset: Some(entry.asset.clone()),
        service_entry_id: entry.service_entry_id.clone(),
        aliases,
        catalog_content_hash,
    }
}

//! Shared text normalization helpers for best-practice and quality-check layers.

use p2a_schema::Node;

pub(crate) fn node_lower_fields(node: &Node) -> (String, String, String, String) {
    let label = node.label.to_ascii_lowercase();
    let sub = node.subtitle.as_deref().unwrap_or("").to_ascii_lowercase();
    let slug = node
        .catalog_ref
        .as_ref()
        .map(|c| c.slug.to_ascii_lowercase())
        .unwrap_or_default();
    let entry_id = node
        .catalog_ref
        .as_ref()
        .map(|c| c.entry_id.to_ascii_lowercase())
        .unwrap_or_default();
    (label, sub, slug, entry_id)
}

pub(crate) fn has_ascii_token(text: &str, targets: &[&str]) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| targets.contains(&tok))
}

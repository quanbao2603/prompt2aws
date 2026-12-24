//! Leaf AWS node classification primitives shared by Vision heuristics and sanity checks.

use p2a_schema::model::{Node, NodeKind};

pub const AI_VISION_EDGE_SANITY_CODE: &str = "AI_VISION_EDGE_SANITY";

pub(crate) fn node_identity_tokens(node: &Node) -> (String, String, String) {
    let entry_id = node
        .catalog_ref
        .as_ref()
        .map(|c| c.entry_id.to_ascii_lowercase())
        .unwrap_or_default();
    let slug = node
        .catalog_ref
        .as_ref()
        .map(|c| c.slug.to_ascii_lowercase())
        .unwrap_or_default();
    let label = node.label.to_ascii_lowercase();
    (entry_id, slug, label)
}

pub(crate) fn is_database_node(node: &Node) -> bool {
    if node.kind == NodeKind::Database {
        return true;
    }
    let (entry_id, slug, label) = node_identity_tokens(node);
    const DB_KEYWORDS: &[&str] = &[
        "dynamodb",
        "rds",
        "aurora",
        "neptune",
        "elasticache",
        "redshift",
    ];
    DB_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw) || contains_ascii_word(&label, kw))
}

pub(crate) fn is_storage_or_backup_node(node: &Node) -> bool {
    if is_database_node(node) {
        return true;
    }
    let (entry_id, slug, label) = node_identity_tokens(node);
    const STORAGE_KEYWORDS: &[&str] = &[
        "simple-storage-service",
        "glacier",
        "aws-backup",
        "storage-gateway",
        "elastic-file-system",
        "fsx",
    ];
    STORAGE_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw))
        || contains_ascii_word(&label, "s3")
        || contains_ascii_word(&label, "backup")
        || contains_ascii_word(&label, "glacier")
        || contains_ascii_word(&label, "efs")
        || contains_ascii_word(&label, "fsx")
}

pub(crate) fn contains_ascii_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = abs + nlen == bytes.len() || !bytes[abs + nlen].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

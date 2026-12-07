//! Enum key normalization and canonical alias mappers for AI wire responses.

/// Normalizes CamelCase, PascalCase, hyphenated, and space-separated enum keys into `snake_case`.
pub fn normalize_enum_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut out = String::with_capacity(trimmed.len() + 4);
    for (idx, &ch) in chars.iter().enumerate() {
        if matches!(ch, '-' | ' ' | '_') {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            continue;
        }
        if ch.is_ascii_uppercase() {
            let prev = idx.checked_sub(1).and_then(|i| chars.get(i)).copied();
            let next = chars.get(idx + 1).copied();
            let boundary = match (prev, next) {
                (Some(p), _) if p.is_ascii_lowercase() || p.is_ascii_digit() => true,
                (Some(p), Some(n)) if p.is_ascii_uppercase() && n.is_ascii_lowercase() => true,
                _ => false,
            };
            if boundary && !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn find_canonical(allowed: &[&'static str], key: &str) -> Option<&'static str> {
    allowed.iter().copied().find(|&c| c == key)
}

pub(super) fn map_actor_alias(key: &str) -> Option<&'static str> {
    match key {
        "ai" | "assistant" | "llm" | "model" => Some("ai"),
        "user" | "human" => Some("user"),
        "cli" => Some("cli"),
        "canvas" => Some("canvas"),
        _ => None,
    }
}

pub(super) fn map_operation_alias(key: &str) -> Option<&'static str> {
    match key {
        "add_container" => Some("add_container"),
        "update_container" => Some("update_container"),
        "delete_container" => Some("delete_container"),
        "add_node" => Some("add_node"),
        "update_node" => Some("update_node"),
        "delete_node" => Some("delete_node"),
        "move_node_parent" => Some("move_node_parent"),
        "add_edge" => Some("add_edge"),
        "update_edge" => Some("update_edge"),
        "delete_edge" => Some("delete_edge"),
        "add_annotation" => Some("add_annotation"),
        "update_annotation" => Some("update_annotation"),
        "delete_annotation" => Some("delete_annotation"),
        _ => None,
    }
}

pub(super) fn map_edge_direction_alias(key: &str) -> Option<&'static str> {
    match key {
        "one_way" | "oneway" | "unidirectional" | "uni_directional" | "single" | "directed"
        | "forward" => Some("one_way"),
        "bidirectional" | "two_way" | "twoway" | "bi_directional" | "both" | "duplex"
        | "double" | "mutual" => Some("bidirectional"),
        "none" | "undirected" | "no_direction" | "neutral" => Some("none"),
        _ => None,
    }
}

pub(super) fn map_edge_relation_alias(key: &str) -> Option<&'static str> {
    match key {
        "traffic" | "network" | "http" | "https" => Some("traffic"),
        "data_read" | "read" => Some("data_read"),
        "data_write" | "write" => Some("data_write"),
        "event_trigger" | "trigger" | "event" | "async" => Some("event_trigger"),
        "deploy" | "deployment" => Some("deploy"),
        "monitoring" | "monitor" | "observability" => Some("monitoring"),
        "auth" | "authentication" | "authorization" => Some("auth"),
        _ => None,
    }
}

pub(super) fn map_edge_emphasis_alias(key: &str) -> Option<&'static str> {
    find_canonical(&["normal", "primary", "muted"], key)
}

pub(super) fn map_sim_action_type_alias(key: &str) -> Option<&'static str> {
    find_canonical(&["read", "write", "trigger"], key)
}

pub(super) fn map_container_kind_alias(key: &str) -> Option<&'static str> {
    find_canonical(
        &[
            "aws_cloud",
            "aws_account",
            "region",
            "vpc",
            "availability_zone",
            "public_subnet",
            "private_subnet",
            "security_group",
            "auto_scaling_group",
            "component_group",
            "on_premises",
            "external_zone",
        ],
        key,
    )
}

pub(super) fn map_border_style_alias(key: &str) -> Option<&'static str> {
    find_canonical(&["solid", "dashed"], key)
}

pub(super) fn map_node_kind_alias(key: &str) -> Option<&'static str> {
    find_canonical(
        &[
            "service",
            "resource",
            "actor",
            "traffic_source",
            "system",
            "database",
            "queue",
            "external_system",
        ],
        key,
    )
}

pub(super) fn map_catalog_entry_kind_alias(key: &str) -> Option<&'static str> {
    match key {
        "service" | "aws_service" => Some("service"),
        other => find_canonical(
            &["category", "resource", "actor", "generic", "group"],
            other,
        ),
    }
}

pub(super) fn map_annotation_kind_alias(key: &str) -> Option<&'static str> {
    find_canonical(&["note", "callout", "legend"], key)
}

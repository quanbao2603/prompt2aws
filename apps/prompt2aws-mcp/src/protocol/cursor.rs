//! Opaque filter-bound pagination cursors (`MCP-0`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

#[derive(Debug, Serialize, Deserialize)]
struct CursorPayload {
    v: u8,
    scope: String,
    filter_hash: String,
    offset: usize,
}

const CURSOR_PREFIX: &str = "p2a_cur_v1:";

/// Computes a deterministic 16-hex-char SHA-256 hash binding a pagination cursor to active filters/toolsets.
pub(crate) fn hash_filter_parts(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"|");
    }
    hex::encode(h.finalize()).chars().take(16).collect()
}

/// Encodes an opaque, filter-bound pagination cursor.
pub(crate) fn encode_cursor(scope: &str, filter_hash: &str, offset: usize) -> String {
    let payload = CursorPayload {
        v: 1,
        scope: scope.to_string(),
        filter_hash: filter_hash.to_string(),
        offset,
    };
    let raw = serde_json::to_vec(&payload).unwrap_or_default();
    format!("{CURSOR_PREFIX}{}", hex::encode(raw))
}

/// Validates and decodes an opaque pagination cursor, rejecting mismatched scope/filters with `-32602`.
pub(crate) fn decode_cursor(
    cursor: &str,
    expected_scope: &str,
    expected_filter_hash: &str,
) -> Result<usize, (i32, String)> {
    let hex_body = cursor
        .trim()
        .strip_prefix(CURSOR_PREFIX)
        .ok_or_else(|| (-32602, "invalid pagination cursor format".to_string()))?;
    let bytes = hex::decode(hex_body)
        .map_err(|_| (-32602, "invalid pagination cursor encoding".to_string()))?;
    let parsed: CursorPayload = serde_json::from_slice(&bytes)
        .map_err(|_| (-32602, "corrupt pagination cursor payload".to_string()))?;
    if parsed.v != 1 || parsed.scope != expected_scope || parsed.filter_hash != expected_filter_hash
    {
        return Err((
            -32602,
            "pagination cursor does not match current query scope or filters".to_string(),
        ));
    }
    Ok(parsed.offset)
}

/// Helper to insert `nextCursor` only when `Some` and return consistent pagination metadata.
pub(crate) fn paginate_slice<T: Clone>(
    items: &[T],
    offset: usize,
    limit: usize,
    scope: &str,
    filter_hash: &str,
) -> (Vec<T>, Option<String>) {
    let total = items.len();
    let start = offset.min(total);
    let end = start.saturating_add(limit).min(total);
    let page = items[start..end].to_vec();
    let next_cursor = if end < total {
        Some(encode_cursor(scope, filter_hash, end))
    } else {
        None
    };
    (page, next_cursor)
}

/// Inserts optional `nextCursor` into a JSON object map cleanly.
pub(crate) fn insert_next_cursor(map: &mut Map<String, Value>, next: Option<&str>) {
    if let Some(c) = next {
        map.insert("nextCursor".to_string(), Value::String(c.to_string()));
    }
}

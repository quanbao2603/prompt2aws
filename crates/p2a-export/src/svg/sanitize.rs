//! Deterministic, allocation-bounded SVG sanitizer for embedded AWS icon symbols.
//!
//! AWS icon SVGs are untrusted input from the network. Before embedding them into
//! the exported document we:
//! 1. Reject any payload containing `<script`, `on*=` handlers, `javascript:` URIs,
//!    `<foreignObject`, or external entity declarations.
//! 2. Rewrite the root `<svg ...>` tag into `<symbol id="..">` with an explicit viewBox.
//! 3. Prefix every internal `id="..."` and matching `url(#...)` reference with a
//!    per-symbol namespace so multiple icons cannot collide inside one document.

use crate::error::ExportError;

const FORBIDDEN_SNIPPETS: &[&str] = &[
    "<script",
    "javascript:",
    "data:text/html",
    "<foreignobject",
    "<!doctype",
    "<!entity",
    "<iframe",
    "<embed",
    "<object",
    "<handler",
];

/// Maximum byte size accepted for a single raw SVG icon asset (2 MiB).
pub const MAX_ICON_SVG_BYTES: usize = 2 * 1024 * 1024;

const EVENT_HANDLERS: &[&str] = &[
    "onload=",
    "onerror=",
    "onclick=",
    "onmouseover=",
    "onmouseout=",
    "onmousemove=",
    "onfocus=",
    "onblur=",
    "onchange=",
    "onsubmit=",
    "onbegin=",
    "onend=",
    "onrepeat=",
    "onactivate=",
    "onstart=",
];

/// Result of sanitizing one icon: a `<symbol>` fragment plus the viewBox used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedSymbol {
    /// Ready-to-embed `<symbol ...>...</symbol>` markup (no surrounding `<defs>`).
    pub symbol_markup: String,
    /// `viewBox` attribute value copied from the source icon, defaulting to `0 0 64 64`.
    pub view_box: String,
}

/// Returns the first attribute value found for `name` inside `tag`.
fn find_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let idx = tag.find(&needle)?;
    let after = &tag[idx + needle.len()..];
    let end = after.find('"')?;
    Some(&after[..end])
}

/// Returns the byte range of the root `<svg ...>` open tag.
fn root_svg_tag_range(svg: &str) -> Option<(usize, usize)> {
    let lower = svg.to_ascii_lowercase();
    let start = lower.find("<svg")?;
    let end = lower[start..].find('>')? + start + 1;
    Some((start, end))
}

/// Sanitizes one raw AWS icon SVG into a namespaced `<symbol>` fragment.
///
/// `namespace` must be a stable `[A-Za-z0-9_-]` token (callers pass a content hash).
pub fn sanitize_icon_to_symbol(
    raw_svg: &str,
    namespace: &str,
) -> Result<SanitizedSymbol, ExportError> {
    if raw_svg.len() > MAX_ICON_SVG_BYTES {
        return Err(ExportError::LimitExceeded {
            limit: "icon_svg_bytes",
            actual: raw_svg.len(),
            max: MAX_ICON_SVG_BYTES,
        });
    }
    let lower = raw_svg.to_ascii_lowercase();
    for snippet in FORBIDDEN_SNIPPETS {
        if lower.contains(snippet) {
            return Err(ExportError::UnsafeIconAsset {
                asset: namespace.to_string(),
                reason: format!("contains forbidden construct '{snippet}'"),
            });
        }
    }
    if has_inline_event_handler(&lower) {
        return Err(ExportError::UnsafeIconAsset {
            asset: namespace.to_string(),
            reason: "contains inline event handler attribute".to_string(),
        });
    }
    if lower.contains("href=\"http")
        || lower.contains("href='http")
        || lower.contains("xlink:href=\"http")
        || lower.contains("xlink:href='http")
    {
        return Err(ExportError::UnsafeIconAsset {
            asset: namespace.to_string(),
            reason: "contains external resource reference".to_string(),
        });
    }

    let (open_start, open_end) =
        root_svg_tag_range(raw_svg).ok_or_else(|| ExportError::MalformedSvg {
            asset: namespace.to_string(),
            reason: "missing <svg> root element".to_string(),
        })?;
    let close_idx = lower
        .rfind("</svg>")
        .ok_or_else(|| ExportError::MalformedSvg {
            asset: namespace.to_string(),
            reason: "missing </svg> closing tag".to_string(),
        })?;
    if close_idx < open_end {
        return Err(ExportError::MalformedSvg {
            asset: namespace.to_string(),
            reason: "</svg> appears before the root open tag".to_string(),
        });
    }

    let open_tag = &raw_svg[open_start..open_end];
    let view_box = find_attr(open_tag, "viewBox")
        .filter(|vb| is_safe_view_box(vb))
        .map(str::to_string)
        .unwrap_or_else(|| "0 0 64 64".to_string());

    let inner = prefix_ids(&raw_svg[open_end..close_idx], namespace);

    let symbol_markup =
        format!("<symbol id=\"sym-{namespace}\" viewBox=\"{view_box}\">{inner}</symbol>");

    Ok(SanitizedSymbol {
        symbol_markup,
        view_box,
    })
}

fn is_safe_view_box(vb: &str) -> bool {
    let trimmed = vb.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 64
        && trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || c == ' ' || c == ',' || c == '.' || c == '-' || c == '+')
}

fn has_inline_event_handler(lower: &str) -> bool {
    if EVENT_HANDLERS.iter().any(|event| lower.contains(event)) {
        return true;
    }
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i + 4 < bytes.len() {
        let is_sep = bytes[i].is_ascii_whitespace() || bytes[i] == b'<' || bytes[i] == b'/';
        if is_sep
            && bytes[i + 1] == b'o'
            && bytes[i + 2] == b'n'
            && bytes[i + 3].is_ascii_alphabetic()
        {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Prefixes `id="x"` / `id='x'` declarations and `url(#x)` / `href="#x"` / `xlink:href="#x"` references.
fn prefix_ids(inner: &str, namespace: &str) -> String {
    let mut out = prefix_quoted_id(inner, "id=\"", '"', namespace);
    out = prefix_quoted_id(&out, "id='", '\'', namespace);
    out = out.replace("url(#", &format!("url(#{namespace}-"));
    out = out.replace("href=\"#", &format!("href=\"#{namespace}-"));
    out = out.replace("href='#", &format!("href='#{namespace}-"));
    out
}

fn prefix_quoted_id(input: &str, needle: &str, quote: char, namespace: &str) -> String {
    let mut out = String::with_capacity(input.len() + 32);
    let mut rest = input;
    while let Some(idx) = rest.find(needle) {
        out.push_str(&rest[..idx]);
        out.push_str(needle);
        let after = &rest[idx + needle.len()..];
        match after.find(quote) {
            Some(end) => {
                out.push_str(namespace);
                out.push('-');
                out.push_str(&after[..end]);
                out.push(quote);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(after);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Escapes text content for safe insertion into SVG text nodes.
pub fn escape_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Escapes a value for safe insertion inside a double-quoted XML attribute.
pub fn escape_attr(raw: &str) -> String {
    escape_text(raw)
}

/// True when the given string is a safe CSS color token (`#rgb`/`#rrggbb`/named).
pub fn is_safe_color(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return false;
    }
    if let Some(hex) = trimmed.strip_prefix('#') {
        return !hex.is_empty() && hex.len() <= 8 && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ' ')
}

//! Bounded `<mxCell>`, `<object>`, and `<mxPoint>` XML scanning and entity unescaping.

use p2a_schema::layout::Point2D;

use crate::error::ExportError;

/// One parsed `<mxCell>` (or `<object><mxCell/></object>`) with its attributes and geometry.
pub(super) struct RawCell {
    pub id: String,
    pub parent: Option<String>,
    pub value: String,
    pub description: Option<String>,
    pub style: String,
    pub vertex: bool,
    pub edge: bool,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub source: Option<String>,
    pub target: Option<String>,
    pub waypoints: Vec<Point2D>,
    pub raw_xml: String,
}

/// Reads one double-quoted attribute value from an XML open tag on a word boundary.
pub(super) fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let mut offset = 0usize;
    while let Some(rel) = tag[offset..].find(&needle) {
        let idx = offset + rel;
        let boundary_ok = idx == 0 || tag.as_bytes()[idx - 1].is_ascii_whitespace();
        let after_start = idx + needle.len();
        if boundary_ok {
            let after = &tag[after_start..];
            let end = after.find('"')?;
            return Some(&after[..end]);
        }
        offset = after_start;
    }
    None
}

/// Unescapes the five predefined XML entities plus numeric character references.
fn unescape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        let Some(semi) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let entity = &after[1..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            other => {
                let decoded = other
                    .strip_prefix("#x")
                    .or_else(|| other.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| {
                        other
                            .strip_prefix('#')
                            .and_then(|dec| dec.parse::<u32>().ok())
                    })
                    .and_then(char::from_u32);
                match decoded {
                    Some(ch) => out.push(ch),
                    None => {
                        out.push_str(after);
                        return out;
                    }
                }
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn parse_waypoints(body: &str) -> Vec<Point2D> {
    let mut pts = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = body[cursor..].find("<mxPoint") {
        let start = cursor + rel;
        let Some(end) = find_tag_end(body, start) else {
            break;
        };
        let tag = &body[start..end];
        if let (Some(xs), Some(ys)) = (attr(tag, "x"), attr(tag, "y")) {
            if let (Ok(x), Ok(y)) = (xs.parse::<f64>(), ys.parse::<f64>()) {
                if x.is_finite() && y.is_finite() {
                    pts.push(Point2D { x, y });
                }
            }
        }
        cursor = end;
    }
    pts
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TagKind {
    MxCell,
    Object,
}

fn find_tag_name(haystack: &str, from: usize, tag: &str) -> Option<usize> {
    let mut offset = from;
    while let Some(rel) = haystack[offset..].find(tag) {
        let idx = offset + rel;
        let next = haystack.as_bytes().get(idx + tag.len()).copied();
        if matches!(next, Some(b) if b.is_ascii_whitespace() || b == b'>' || b == b'/') {
            return Some(idx);
        }
        offset = idx + tag.len();
    }
    None
}

fn find_next_cell_or_object(graph: &str, from: usize) -> Option<(usize, TagKind)> {
    let cell_pos = find_tag_name(graph, from, "<mxCell");
    let obj_pos = find_tag_name(graph, from, "<object");
    match (cell_pos, obj_pos) {
        (Some(c), Some(o)) if o < c => Some((o, TagKind::Object)),
        (Some(c), _) => Some((c, TagKind::MxCell)),
        (None, Some(o)) => Some((o, TagKind::Object)),
        (None, None) => None,
    }
}

fn find_tag_end(xml: &str, tag_start: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut in_quotes = false;
    let mut i = tag_start;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => in_quotes = !in_quotes,
            b'>' if !in_quotes => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_mxcell_at(
    xml: &str,
    cell_start: usize,
    object_open: Option<&str>,
    wrapper_raw_xml: Option<&str>,
) -> Option<(RawCell, usize)> {
    let tag_end = find_tag_end(xml, cell_start)?;
    let open_tag = &xml[cell_start..tag_end];
    let self_closing = open_tag.ends_with("/>");

    let (body, next) = if self_closing {
        (String::new(), tag_end)
    } else {
        match xml[tag_end..].find("</mxCell>") {
            Some(inner_rel) => {
                let inner_end = tag_end + inner_rel;
                (
                    xml[tag_end..inner_end].to_string(),
                    inner_end + "</mxCell>".len(),
                )
            }
            None => (String::new(), tag_end),
        }
    };

    let raw_xml = match wrapper_raw_xml {
        Some(full) => full.to_string(),
        None => {
            let mut s = String::new();
            s.push_str(open_tag);
            if !self_closing {
                s.push_str(&body);
                s.push_str("</mxCell>");
            }
            s
        }
    };

    let id = attr(open_tag, "id")
        .filter(|s| !s.is_empty())
        .or_else(|| object_open.and_then(|o| attr(o, "id")))
        .map(unescape_xml)
        .unwrap_or_default();
    let value_raw = attr(open_tag, "value")
        .filter(|s| !s.is_empty())
        .or_else(|| object_open.and_then(|o| attr(o, "label")))
        .unwrap_or_default();
    let description = object_open
        .and_then(|o| attr(o, "p2a_description"))
        .map(unescape_xml)
        .filter(|s| !s.is_empty());

    let cell = RawCell {
        id,
        parent: attr(open_tag, "parent").map(str::to_string),
        value: unescape_xml(value_raw),
        description,
        style: attr(open_tag, "style").unwrap_or_default().to_string(),
        vertex: attr(open_tag, "vertex") == Some("1"),
        edge: attr(open_tag, "edge") == Some("1"),
        x: attr(&body, "x")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0),
        y: attr(&body, "y")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0),
        w: attr(&body, "width")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0),
        h: attr(&body, "height")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0),
        source: attr(open_tag, "source").map(str::to_string),
        target: attr(open_tag, "target").map(str::to_string),
        waypoints: parse_waypoints(&body),
        raw_xml,
    };

    Some((cell, next))
}

/// Splits `<mxCell>` and `<object><mxCell/></object>` occurrences out of a graph model
/// with an explicit cell-count ceiling (`ExportError::LimitExceeded`).
pub(super) fn parse_cells(graph: &str, max_cells: usize) -> Result<Vec<RawCell>, ExportError> {
    let mut cells = Vec::new();
    let mut cursor = 0usize;

    while let Some((start, kind)) = find_next_cell_or_object(graph, cursor) {
        match kind {
            TagKind::MxCell => {
                if cells.len() >= max_cells {
                    return Err(ExportError::LimitExceeded {
                        limit: "drawio_max_cells",
                        actual: cells.len() + 1,
                        max: max_cells,
                    });
                }
                let Some((cell, next)) = parse_mxcell_at(graph, start, None, None) else {
                    break;
                };
                cells.push(cell);
                cursor = next;
            }
            TagKind::Object => {
                let Some(obj_tag_end) = find_tag_end(graph, start) else {
                    break;
                };
                let obj_open = &graph[start..obj_tag_end];
                if obj_open.ends_with("/>") {
                    cursor = obj_tag_end;
                    continue;
                }
                let Some(close_rel) = graph[obj_tag_end..].find("</object>") else {
                    cursor = obj_tag_end;
                    continue;
                };
                let obj_close = obj_tag_end + close_rel;
                let next_cursor = obj_close + "</object>".len();
                let obj_inner = &graph[obj_tag_end..obj_close];

                if let Some(cell_rel) = find_tag_name(obj_inner, 0, "<mxCell") {
                    if cells.len() >= max_cells {
                        return Err(ExportError::LimitExceeded {
                            limit: "drawio_max_cells",
                            actual: cells.len() + 1,
                            max: max_cells,
                        });
                    }
                    let full_raw = &graph[start..next_cursor];
                    if let Some((cell, _)) =
                        parse_mxcell_at(obj_inner, cell_rel, Some(obj_open), Some(full_raw))
                    {
                        cells.push(cell);
                    }
                }
                cursor = next_cursor;
            }
        }
        if cursor >= graph.len() {
            break;
        }
    }

    Ok(cells)
}

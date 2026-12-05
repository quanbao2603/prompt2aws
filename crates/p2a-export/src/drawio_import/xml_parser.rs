//! Bounded `<mxCell>` and `<mxPoint>` XML scanning and entity unescaping.

use p2a_schema::layout::Point2D;

use crate::error::ExportError;

/// One parsed `<mxCell>` occurrence with its tag attributes and geometry.
pub(super) struct RawCell {
    pub id: String,
    pub parent: Option<String>,
    pub value: String,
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

/// Reads one attribute value from an XML open tag.
pub(super) fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let idx = tag.find(&needle)?;
    let after = &tag[idx + needle.len()..];
    let end = after.find('"')?;
    Some(&after[..end])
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
        let Some(end_rel) = body[start..].find('>') else {
            break;
        };
        let tag = &body[start..start + end_rel + 1];
        if let (Some(xs), Some(ys)) = (attr(tag, "x"), attr(tag, "y")) {
            if let (Ok(x), Ok(y)) = (xs.parse::<f64>(), ys.parse::<f64>()) {
                if x.is_finite() && y.is_finite() {
                    pts.push(Point2D { x, y });
                }
            }
        }
        cursor = start + end_rel + 1;
    }
    pts
}

/// Splits `<mxCell .../>` and `<mxCell ...>...</mxCell>` occurrences out of a graph model
/// with an explicit cell-count ceiling (`ExportError::LimitExceeded`).
pub(super) fn parse_cells(graph: &str, max_cells: usize) -> Result<Vec<RawCell>, ExportError> {
    let mut cells = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel) = graph[cursor..].find("<mxCell") {
        if cells.len() >= max_cells {
            return Err(ExportError::LimitExceeded {
                limit: "drawio_max_cells",
                actual: cells.len() + 1,
                max: max_cells,
            });
        }
        let start = cursor + rel;
        let Some(close_rel) = graph[start..].find('>') else {
            break;
        };
        let tag_end = start + close_rel + 1;
        let open_tag = &graph[start..tag_end];
        let self_closing = open_tag.ends_with("/>");

        let (body, next) = if self_closing {
            (String::new(), tag_end)
        } else {
            match graph[tag_end..].find("</mxCell>") {
                Some(inner_rel) => {
                    let inner_end = tag_end + inner_rel;
                    (
                        graph[tag_end..inner_end].to_string(),
                        inner_end + "</mxCell>".len(),
                    )
                }
                None => (String::new(), tag_end),
            }
        };

        let mut raw_xml = String::new();
        raw_xml.push_str(open_tag);
        if !self_closing {
            raw_xml.push_str(&body);
            raw_xml.push_str("</mxCell>");
        }

        cells.push(RawCell {
            id: attr(open_tag, "id").unwrap_or_default().to_string(),
            parent: attr(open_tag, "parent").map(str::to_string),
            value: unescape_xml(attr(open_tag, "value").unwrap_or_default()),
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
        });

        cursor = next;
        if cursor >= graph.len() {
            break;
        }
    }

    Ok(cells)
}

//! Zero-dependency, bounded, iterative XML parser and AWS Query/REST-XML JSON normalizer.
//!
//! Security & correctness invariants:
//! - Non-recursive iterative stack parser (`MAX_XML_DEPTH = 32`, `MAX_XML_NODES = 100_000`).
//! - Rejects `<!DOCTYPE` and `<!ENTITY` declarations (XXE prevention).
//! - Unescapes standard XML entities & numeric character references; preserves literal CDATA.
//! - Never collapses 1-element AWS XML lists (`<item>`, `<member>`, `<Bucket>`, `<DBInstance>`,
//!   `<Subnet>`, `<DistributionSummary>`, `<QueueUrl>`) into scalar objects/strings.

use std::collections::BTreeMap;

use p2a_ports::{port_error_codes, PortError, PortErrorCategory};
use serde_json::{Map, Value};

pub(super) const MAX_XML_DEPTH: usize = 32;
pub(super) const MAX_XML_NODES: usize = 100_000;

pub(super) fn str_cursor(val: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|&k| {
        val.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}

const ALWAYS_ARRAY_TAGS: &[&str] = &[
    "item",
    "member",
    "Bucket",
    "DBInstance",
    "DBCluster",
    "Subnet",
    "DistributionSummary",
    "QueueUrl",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct XmlNode {
    pub name: String,
    pub text: String,
    pub children: Vec<XmlNode>,
}

fn xml_err(msg: impl Into<String>) -> PortError {
    PortError::new(
        port_error_codes::INVALID_RESPONSE,
        PortErrorCategory::InvalidResponse,
        msg.into(),
        false,
    )
}

pub(super) fn parse_aws_xml(bytes: &[u8]) -> Result<Value, PortError> {
    let root = parse_xml(bytes)?;
    let mut top = Map::new();
    top.insert(root.name.clone(), node_to_json_iterative(&root)?);
    Ok(Value::Object(top))
}

pub(super) fn parse_xml(bytes: &[u8]) -> Result<XmlNode, PortError> {
    let raw = std::str::from_utf8(bytes)
        .map_err(|e| xml_err(format!("AWS XML response is not valid UTF-8: {e}")))?;
    let src = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);

    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    let mut node_count: usize = 0;
    let mut pos: usize = 0;

    while pos < src.len() {
        let Some(rel_lt) = src[pos..].find('<') else {
            let tail = &src[pos..];
            if !tail.trim().is_empty() {
                if let Some(top) = stack.last_mut() {
                    if top.children.is_empty() {
                        top.text.push_str(&unescape_xml_entities(tail));
                    }
                } else {
                    return Err(xml_err("unexpected trailing text outside root XML element"));
                }
            }
            break;
        };

        let lt_idx = pos + rel_lt;
        if lt_idx > pos {
            let text = &src[pos..lt_idx];
            if let Some(top) = stack.last_mut() {
                if top.children.is_empty() && !text.trim().is_empty() {
                    top.text.push_str(&unescape_xml_entities(text));
                }
            } else if !text.trim().is_empty() {
                return Err(xml_err("unexpected text before root XML element"));
            }
        }

        let rest = &src[lt_idx..];
        if let Some(after) = rest.strip_prefix("<?") {
            let Some(end) = after.find("?>") else {
                return Err(xml_err("unterminated XML processing instruction"));
            };
            pos = lt_idx + 2 + end + 2;
        } else if let Some(after) = rest.strip_prefix("<!--") {
            let Some(end) = after.find("-->") else {
                return Err(xml_err("unterminated XML comment"));
            };
            pos = lt_idx + 4 + end + 3;
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let Some(end) = after.find("]]>") else {
                return Err(xml_err("unterminated XML CDATA section"));
            };
            if let Some(top) = stack.last_mut() {
                if top.children.is_empty() {
                    top.text.push_str(&after[..end]);
                }
            }
            pos = lt_idx + 9 + end + 3;
        } else if rest.starts_with("<!") {
            return Err(xml_err(
                "XML DOCTYPE/ENTITY declarations are forbidden in AWS responses",
            ));
        } else if let Some(after) = rest.strip_prefix("</") {
            let Some(end) = after.find('>') else {
                return Err(xml_err("unterminated XML closing tag"));
            };
            let close_name = strip_ns_prefix(after[..end].trim());
            let Some(popped) = stack.pop() else {
                return Err(xml_err(format!(
                    "unexpected closing XML tag </{close_name}>"
                )));
            };
            if popped.name != close_name {
                return Err(xml_err(format!(
                    "mismatched XML closing tag: expected </{}>, got </{close_name}>",
                    popped.name
                )));
            }
            attach_completed_node(popped, &mut stack, &mut root)?;
            pos = lt_idx + 2 + end + 1;
        } else {
            let tag_end =
                find_tag_end(&rest[1..]).ok_or_else(|| xml_err("unterminated XML opening tag"))?;
            let inside = rest[1..1 + tag_end].trim();
            let (header, self_closing) = match inside.strip_suffix('/') {
                Some(h) => (h.trim_end(), true),
                None => (inside, false),
            };
            let raw_name = header.split_whitespace().next().unwrap_or_default();
            let name = strip_ns_prefix(raw_name).to_string();
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            {
                return Err(xml_err(format!("invalid XML tag name '{raw_name}'")));
            }
            node_count += 1;
            if node_count > MAX_XML_NODES {
                return Err(xml_err(format!(
                    "XML node count exceeded max limit ({MAX_XML_NODES})"
                )));
            }
            if stack.len() + 1 > MAX_XML_DEPTH {
                return Err(xml_err(format!(
                    "XML nesting depth exceeded max limit ({MAX_XML_DEPTH})"
                )));
            }
            let node = XmlNode {
                name,
                text: String::new(),
                children: Vec::new(),
            };
            if self_closing {
                attach_completed_node(node, &mut stack, &mut root)?;
            } else {
                stack.push(node);
            }
            pos = lt_idx + 1 + tag_end + 1;
        }
    }

    if !stack.is_empty() {
        return Err(xml_err("unclosed XML elements at end of document"));
    }
    root.ok_or_else(|| xml_err("empty AWS XML response"))
}

fn attach_completed_node(
    node: XmlNode,
    stack: &mut [XmlNode],
    root: &mut Option<XmlNode>,
) -> Result<(), PortError> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
        Ok(())
    } else if root.is_some() {
        Err(xml_err("multiple root elements in XML document"))
    } else {
        *root = Some(node);
        Ok(())
    }
}

fn strip_ns_prefix(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn find_tag_end(slice: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in slice.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None => {}
        }
    }
    None
}

fn node_to_json_iterative(root: &XmlNode) -> Result<Value, PortError> {
    enum Frame<'a> {
        Enter(&'a XmlNode),
        Exit(&'a XmlNode),
    }

    let mut frames: Vec<Frame<'_>> = Vec::with_capacity(32);
    let mut values: Vec<Value> = Vec::with_capacity(32);
    frames.push(Frame::Enter(root));

    while let Some(frame) = frames.pop() {
        match frame {
            Frame::Enter(node) => {
                if node.children.is_empty() {
                    let s = if node.text.trim().is_empty() {
                        String::new()
                    } else {
                        node.text.clone()
                    };
                    values.push(Value::String(s));
                } else {
                    frames.push(Frame::Exit(node));
                    for child in node.children.iter().rev() {
                        frames.push(Frame::Enter(child));
                    }
                }
            }
            Frame::Exit(node) => {
                let child_count = node.children.len();
                let split_at = values.len().saturating_sub(child_count);
                let child_vals: Vec<Value> = values.drain(split_at..).collect();
                let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
                for child in &node.children {
                    *counts.entry(child.name.as_str()).or_insert(0) += 1;
                }
                let mut map = Map::new();
                for (child, val) in node.children.iter().zip(child_vals) {
                    let key = &child.name;
                    let force_arr = counts.get(key.as_str()).copied().unwrap_or(0) > 1
                        || ALWAYS_ARRAY_TAGS.contains(&key.as_str());
                    if force_arr {
                        match map.get_mut(key) {
                            Some(Value::Array(arr)) => arr.push(val),
                            _ => {
                                map.insert(key.clone(), Value::Array(vec![val]));
                            }
                        }
                    } else {
                        map.insert(key.clone(), val);
                    }
                }
                values.push(Value::Object(map));
            }
        }
    }

    values
        .pop()
        .ok_or_else(|| xml_err("internal XML conversion stack empty"))
}

fn unescape_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';') {
            let entity = &after_amp[..semi];
            if let Some(ch) = decode_entity(entity) {
                out.push(ch);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .filter(|&cp| cp != 0)
                .and_then(char::from_u32)
        }
        _ if entity.starts_with('#') => entity[1..]
            .parse::<u32>()
            .ok()
            .filter(|&cp| cp != 0)
            .and_then(char::from_u32),
        _ => None,
    }
}

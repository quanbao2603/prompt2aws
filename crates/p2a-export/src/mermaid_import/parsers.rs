//! Mermaid `flowchart`/`graph` (with chained arrows and nested subgraphs) and `sequenceDiagram` parsers.

use p2a_catalog::CatalogRegistry;
use p2a_schema::model::FlowDirection;

use super::{parse_direction, MermaidImportOptions, ParseState};
use crate::error::ExportError;

pub(crate) fn extract_shape_and_label(chunk: &str) -> (String, Option<String>) {
    let trimmed = chunk.trim();
    let open_pos = trimmed
        .char_indices()
        .find(|(_, ch)| matches!(ch, '[' | '(' | '{'));
    let Some((idx, _)) = open_pos else {
        return (trimmed.to_string(), None);
    };
    let id = trimmed[..idx].trim().to_string();
    let rest = trimmed[idx..].to_string();
    let label = rest
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
        .or_else(|| rest.strip_prefix("[(").and_then(|s| s.strip_suffix(")]")))
        .or_else(|| rest.strip_prefix("((").and_then(|s| s.strip_suffix("))")))
        .or_else(|| rest.strip_prefix("([").and_then(|s| s.strip_suffix("])")))
        .or_else(|| rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
        .or_else(|| rest.strip_prefix('(').and_then(|s| s.strip_suffix(')')))
        .or_else(|| rest.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
        .map(str::to_string);
    (id, label)
}

#[derive(Clone, Copy)]
struct ArrowMatch<'a> {
    start: usize,
    end: usize,
    dashed: bool,
    inline_label: Option<&'a str>,
}

fn consider_arrow<'a>(cur: &mut Option<ArrowMatch<'a>>, cand: ArrowMatch<'a>) {
    let better = match cur {
        None => true,
        Some(existing) => {
            cand.start < existing.start
                || (cand.start == existing.start
                    && (cand.end - cand.start) > (existing.end - existing.start))
        }
    };
    if better {
        *cur = Some(cand);
    }
}

fn find_next_arrow(input: &str) -> Option<ArrowMatch<'_>> {
    let mut best: Option<ArrowMatch<'_>> = None;

    for (tok, dashed) in [
        ("-.->", true),
        ("==>", false),
        ("-->", false),
        ("->>", false),
        ("---", false),
    ] {
        if let Some(pos) = input.find(tok) {
            consider_arrow(
                &mut best,
                ArrowMatch {
                    start: pos,
                    end: pos + tok.len(),
                    dashed,
                    inline_label: None,
                },
            );
        }
    }
    // Inline labeled edge `-- label -->` or `-- label ---`.
    if let Some(p1) = input.find("-- ") {
        let search_from = p1 + 3;
        if let Some(rel) = input[search_from..].find("-->") {
            let p2 = search_from + rel;
            consider_arrow(
                &mut best,
                ArrowMatch {
                    start: p1,
                    end: p2 + 3,
                    dashed: false,
                    inline_label: Some(input[p1 + 3..p2].trim()),
                },
            );
        } else if let Some(rel) = input[search_from..].find("---") {
            let p2 = search_from + rel;
            consider_arrow(
                &mut best,
                ArrowMatch {
                    start: p1,
                    end: p2 + 3,
                    dashed: false,
                    inline_label: Some(input[p1 + 3..p2].trim()),
                },
            );
        }
    }
    best
}

pub(crate) fn parse_flowchart<'a>(
    input: &str,
    registry: &'a CatalogRegistry,
    options: &MermaidImportOptions,
) -> Result<(ParseState<'a>, FlowDirection), ExportError> {
    let mut state = ParseState::new(registry, options.max_elements);
    let mut direction = FlowDirection::Lr;
    let mut saw_header = false;

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if !saw_header && (lower.starts_with("flowchart") || lower.starts_with("graph")) {
            saw_header = true;
            let dir_tok = line.split_whitespace().nth(1);
            direction = parse_direction(dir_tok);
            continue;
        }
        if lower.starts_with("classdef ")
            || lower.starts_with("class ")
            || lower.starts_with("style ")
            || lower.starts_with("linkstyle ")
        {
            continue;
        }
        if lower == "end" {
            state.container_stack.pop();
            continue;
        }
        if let Some(rest) = line.strip_prefix("subgraph").or_else(|| {
            if lower.starts_with("subgraph") {
                Some(&line["subgraph".len()..])
            } else {
                None
            }
        }) {
            let trimmed = rest.trim();
            let (id, label_opt) = if let Some(bracket) = trimmed.find('[') {
                if trimmed.ends_with(']') {
                    (
                        trimmed[..bracket].trim().to_string(),
                        trimmed[bracket + 1..trimmed.len() - 1].to_string(),
                    )
                } else {
                    (trimmed.to_string(), trimmed.to_string())
                }
            } else {
                (trimmed.to_string(), trimmed.to_string())
            };
            let raw_id = if id.is_empty() {
                format!("group_{}", state.containers.len() + 1)
            } else {
                id
            };
            state.push_subgraph(&raw_id, &label_opt)?;
            continue;
        }

        // Parse chained edges left-to-right on a single line: A -->|lbl| B -.-> C
        if let Some(first_arrow) = find_next_arrow(line) {
            let first_expr = line[..first_arrow.start].trim();
            let (first_id, first_lbl) = extract_shape_and_label(first_expr);
            let mut prev_id = if !first_id.is_empty() {
                if let Some(lbl) = first_lbl.as_deref() {
                    state.ensure_node(&first_id, Some(lbl))?
                } else {
                    first_id
                }
            } else {
                String::new()
            };

            let mut cursor = &line[first_arrow.end..];
            let mut arrow = first_arrow;
            while !prev_id.is_empty() {
                let mut edge_label = arrow.inline_label;
                let mut after = cursor.trim_start();
                if edge_label.is_none() {
                    if let Some(rest) = after.strip_prefix('|') {
                        if let Some(end_pipe) = rest.find('|') {
                            edge_label = Some(rest[..end_pipe].trim());
                            after = rest[end_pipe + 1..].trim_start();
                        }
                    }
                }
                if let Some(next_arrow) = find_next_arrow(after) {
                    let mid_expr = after[..next_arrow.start].trim();
                    let (mid_id, mid_lbl) = extract_shape_and_label(mid_expr);
                    if !mid_id.is_empty() {
                        let next_id = if let Some(lbl) = mid_lbl.as_deref() {
                            state.ensure_node(&mid_id, Some(lbl))?
                        } else {
                            mid_id
                        };
                        state.add_edge(&prev_id, &next_id, edge_label, arrow.dashed)?;
                        prev_id = next_id;
                        arrow = next_arrow;
                        cursor = &after[next_arrow.end..];
                        continue;
                    }
                } else {
                    let (right_id, right_lbl) = extract_shape_and_label(after);
                    if !right_id.is_empty() {
                        if let Some(lbl) = right_lbl.as_deref() {
                            state.ensure_node(&right_id, Some(lbl))?;
                        }
                        state.add_edge(&prev_id, &right_id, edge_label, arrow.dashed)?;
                    }
                }
                break;
            }
            continue;
        }

        // Standalone node declaration
        let (node_id, node_lbl) = extract_shape_and_label(line);
        if !node_id.is_empty() && node_id != "end" {
            state.ensure_node(&node_id, node_lbl.as_deref())?;
        }
    }

    if !saw_header && state.nodes.is_empty() && state.containers.is_empty() {
        return Err(ExportError::InvalidInput {
            reason: "Mermaid input contains no recognizable flowchart or sequenceDiagram content"
                .to_string(),
        });
    }
    Ok((state, direction))
}

pub(crate) fn parse_sequence<'a>(
    input: &str,
    registry: &'a CatalogRegistry,
    options: &MermaidImportOptions,
) -> Result<ParseState<'a>, ExportError> {
    let mut state = ParseState::new(registry, options.max_elements);
    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("sequencediagram") || lower.starts_with("autonumber") {
            continue;
        }
        if lower.starts_with("participant ") || lower.starts_with("actor ") {
            let rest = line.split_once(' ').map(|x| x.1).unwrap_or("").trim();
            let (id, label) = if let Some((lhs, rhs)) = rest.split_once(" as ") {
                (lhs.trim().to_string(), rhs.trim().to_string())
            } else {
                (rest.to_string(), rest.to_string())
            };
            if !id.is_empty() {
                state.ensure_node(&id, Some(&label))?;
            }
            continue;
        }
        // Sequence message: A->>B: label
        if let Some((lhs, rhs)) = line.split_once(':') {
            let arrow = [("-->>", true), ("->>", false), ("-->", true), ("->", false)]
                .into_iter()
                .find_map(|(tok, dashed)| lhs.find(tok).map(|p| (tok, dashed, p)));
            if let Some((tok, dashed, pos)) = arrow {
                let src = lhs[..pos].trim();
                let dst = lhs[pos + tok.len()..].trim();
                if !src.is_empty() && !dst.is_empty() {
                    state.ensure_node(src, None)?;
                    state.ensure_node(dst, None)?;
                    state.add_edge(src, dst, Some(rhs.trim()), dashed)?;
                }
            }
        }
    }
    if state.nodes.is_empty() {
        return Err(ExportError::InvalidInput {
            reason: "sequenceDiagram contains no participants or messages".to_string(),
        });
    }
    Ok(state)
}

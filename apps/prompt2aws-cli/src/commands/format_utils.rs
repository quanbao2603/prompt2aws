//! Pure formatting helpers for UTC ISO-8601 timestamps, TTLs, shell-quoted argv,
//! canonical JSON/YAML output selection, and proposal diff summaries (`C-P0-1`..`C-P0-3`).

use std::path::Path;

use p2a_schema::profiles::SimulationRunStatus;
use p2a_schema::{to_canonical_json, to_canonical_yaml, ArchitectureDocument};
use serde_json::Value;

use crate::commands::CliFailure;

/// Formats a Unix epoch timestamp (seconds) as UTC ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_utc_iso(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let rem = epoch_secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn format_duration_short(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        let h = secs / 3_600;
        let m = (secs % 3_600) / 60;
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h{m}m")
        }
    } else {
        let d = secs / 86_400;
        let h = (secs % 86_400) / 3_600;
        if h == 0 {
            format!("{d}d")
        } else {
            format!("{d}d{h}h")
        }
    }
}

/// Formats an expiration epoch timestamp as `YYYY-MM-DDTHH:MM:SSZ (expires in ...)` or `(expired ... ago)`.
pub fn format_utc_iso_and_ttl(epoch_secs: u64, now_secs: u64) -> String {
    let iso = format_utc_iso(epoch_secs);
    if epoch_secs >= now_secs {
        format!(
            "{iso} (expires in {})",
            format_duration_short(epoch_secs - now_secs)
        )
    } else {
        format!(
            "{iso} (expired {} ago)",
            format_duration_short(now_secs - epoch_secs)
        )
    }
}

/// Quotes an argument vector into a copy-pasteable shell command string.
pub fn shell_quote_argv(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if !arg.is_empty()
                && arg.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, '.' | '_' | '-' | '/' | '=' | ':' | '@')
                })
            {
                arg.clone()
            } else {
                let escaped = arg.replace('\'', "'\\''");
                format!("'{escaped}'")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Returns `true` when `path` has a case-insensitive `.json` extension.
pub fn is_json_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

/// Serializes `doc` to canonical JSON if `path` ends in `.json`, otherwise canonical YAML.
pub fn serialize_canonical_for_path(
    doc: &ArchitectureDocument,
    path: &Path,
) -> Result<String, CliFailure> {
    let out = if is_json_extension(path) {
        to_canonical_json(doc)
    } else {
        to_canonical_yaml(doc)
    };
    out.map_err(|err| CliFailure::runtime(format!("failed serializing document: {err}")))
}

/// Formats a `SimulationRunStatus` as canonical lowercase string (no `{:?}`).
pub const fn format_sim_status(status: SimulationRunStatus) -> &'static str {
    match status {
        SimulationRunStatus::Pending => "pending",
        SimulationRunStatus::Running => "running",
        SimulationRunStatus::Succeeded => "succeeded",
        SimulationRunStatus::Failed => "failed",
        SimulationRunStatus::Cancelled => "cancelled",
    }
}

/// Extracts a `Vec<String>` from a JSON array value safely.
pub fn json_array_to_strings(val: &Value) -> Vec<String> {
    val.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn count_field(diff: &Value, key: &str) -> usize {
    diff.get(key)
        .map(|v| {
            v.as_array()
                .map(|a| a.len())
                .or_else(|| v.as_u64().map(|n| n as usize))
                .unwrap_or(0)
        })
        .unwrap_or(0)
}

/// Prints a concise human-readable summary of a proposal `diff` JSON payload (<= 25 op lines).
pub fn print_proposal_diff_text(diff: &Value) {
    if diff.is_null() {
        return;
    }
    let c_add = count_field(diff, "added_containers");
    let c_upd = count_field(diff, "updated_containers");
    let c_del = count_field(diff, "deleted_containers");
    let n_add = count_field(diff, "added_nodes");
    let n_upd = count_field(diff, "updated_nodes");
    let n_del = count_field(diff, "deleted_nodes");
    let e_add = count_field(diff, "added_edges");
    let e_upd = count_field(diff, "updated_edges");
    let e_del = count_field(diff, "deleted_edges");
    let a_add = count_field(diff, "added_annotations");
    let a_upd = count_field(diff, "updated_annotations");
    let a_del = count_field(diff, "deleted_annotations");
    let p_add = count_field(diff, "added_pages");
    let p_upd = count_field(diff, "updated_pages");
    let p_del = count_field(diff, "deleted_pages");

    if let Some(summary) = diff
        .get("patch_summary")
        .or_else(|| diff.get("summary"))
        .and_then(Value::as_str)
    {
        if !summary.trim().is_empty() {
            println!("Diff:      {summary}");
        }
    }
    println!(
        "DiffCounts: containers +{c_add}/~{c_upd}/-{c_del} | nodes +{n_add}/~{n_upd}/-{n_del} | edges +{e_add}/~{e_upd}/-{e_del} | annotations +{a_add}/~{a_upd}/-{a_del} | pages +{p_add}/~{p_upd}/-{p_del}"
    );

    let mut lines: Vec<String> = Vec::new();
    if let Some(bullets) = diff.get("bullet_lines").and_then(Value::as_array) {
        for b in bullets {
            if let Some(s) = b.as_str() {
                lines.push(s.to_string());
            }
        }
    } else if let Some(ops) = diff.get("operations").and_then(Value::as_array) {
        for op in ops {
            let kind = op.get("op").and_then(Value::as_str).unwrap_or("op");
            let id = op
                .get("id")
                .or_else(|| op.get("node").and_then(|n| n.get("id")))
                .or_else(|| op.get("container").and_then(|c| c.get("id")))
                .or_else(|| op.get("edge").and_then(|e| e.get("id")))
                .or_else(|| op.get("annotation").and_then(|a| a.get("id")))
                .and_then(Value::as_str)
                .unwrap_or("-");
            lines.push(format!("{kind}: {id}"));
        }
    }

    const MAX_LINES: usize = 25;
    for line in lines.iter().take(MAX_LINES) {
        println!("  {line}");
    }
    if lines.len() > MAX_LINES {
        println!(
            "  ... ({} more operation(s); pass --json for full diff)",
            lines.len() - MAX_LINES
        );
    }
}

/// Prints a paginated text view of a proposal page section (`summary|containers|nodes|edges|annotations`).
pub fn print_proposal_page_section_text(
    doc: &ArchitectureDocument,
    page_idx: usize,
    section: &str,
    offset: usize,
) {
    let Some(pg) = doc.pages.get(page_idx) else {
        println!(
            "Page[{page_idx}]: (out of range; total_pages={})",
            doc.pages.len()
        );
        return;
    };
    const TEXT_SLICE: usize = 25;
    match section {
        "containers" => {
            let items = &pg.topology.containers;
            println!(
                "Page[{page_idx}] containers ({} total, offset={offset}):",
                items.len()
            );
            for c in items.iter().skip(offset).take(TEXT_SLICE) {
                let kind_str = serde_json::to_value(&c.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "container".to_string());
                println!("  {} | kind={} | {}", c.id, kind_str, c.label);
            }
        }
        "nodes" => {
            let items = &pg.topology.nodes;
            println!(
                "Page[{page_idx}] nodes ({} total, offset={offset}):",
                items.len()
            );
            for n in items.iter().skip(offset).take(TEXT_SLICE) {
                let slug = n
                    .catalog_ref
                    .as_ref()
                    .map(|r| r.slug.as_str())
                    .unwrap_or("-");
                println!("  {} | {} | slug={}", n.id, n.label, slug);
            }
        }
        "edges" => {
            let items = &pg.topology.edges;
            println!(
                "Page[{page_idx}] edges ({} total, offset={offset}):",
                items.len()
            );
            for e in items.iter().skip(offset).take(TEXT_SLICE) {
                println!(
                    "  {} | {} -> {} | {}",
                    e.id,
                    e.from,
                    e.to,
                    e.label.as_deref().unwrap_or("-")
                );
            }
        }
        "annotations" => {
            let items = &pg.topology.annotations;
            println!(
                "Page[{page_idx}] annotations ({} total, offset={offset}):",
                items.len()
            );
            for a in items.iter().skip(offset).take(TEXT_SLICE) {
                println!("  {} | {}", a.id, a.text);
            }
        }
        _ => println!(
            "Page[{page_idx}]: {} ({}) | containers={} nodes={} edges={} annotations={}",
            pg.id,
            pg.name,
            pg.topology.containers.len(),
            pg.topology.nodes.len(),
            pg.topology.edges.len(),
            pg.topology.annotations.len()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_utc_iso_ttl_and_shell_quotes_correctly() {
        assert_eq!(format_utc_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_iso(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(
            format_utc_iso_and_ttl(1_700_000_720, 1_700_000_000),
            "2023-11-14T22:25:20Z (expires in 12m)"
        );
        assert_eq!(
            format_utc_iso_and_ttl(1_699_999_760, 1_700_000_000),
            "2023-11-14T22:09:20Z (expired 4m ago)"
        );

        let quoted = shell_quote_argv(&[
            "prompt2aws".to_string(),
            "proposals".to_string(),
            "show".to_string(),
            "prop#1".to_string(),
            "--doc".to_string(),
            "doc/a b&x=1".to_string(),
        ]);
        assert_eq!(
            quoted,
            "prompt2aws proposals show 'prop#1' --doc 'doc/a b&x=1'"
        );
    }
}

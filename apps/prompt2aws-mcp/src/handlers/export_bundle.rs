//! SARIF 2.1.0 and multi-page SVG/PNG ZIP bundle export helpers for `p2a_export_architecture` (`P2-2`).

use std::collections::BTreeMap;
use std::io::{Cursor, Write as _};

use p2a_application::{
    redact_chat_text, ExportArchitectureRequest, ExportArchitectureService, ExportFormat,
};
use p2a_ports::CancellationCheck;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;

const MAX_BUNDLE_PAGES: usize = 32;
const MAX_BUNDLE_UNCOMPRESSED_BYTES: usize = 48 * 1024 * 1024;
const MAX_BUNDLE_PNG_PIXELS: u64 = 64_000_000;
const EXPORTER_VERSION: &str = "p2a-export/1";

pub(crate) struct BundledExportResult {
    pub format: String,
    pub bytes: Vec<u8>,
    pub provenance: Value,
}

#[derive(Serialize)]
struct BundlePageEntry {
    page_id: String,
    page_name: String,
    filename: String,
    byte_len: usize,
}

pub(crate) fn export_sarif_output(
    ctx: &McpExecutionContext,
    doc: &ArchitectureDocument,
) -> Result<BundledExportResult, ToolExecError> {
    let policy = ctx.effective_policy();
    let waivers = ctx.resolve_trusted_waivers(doc.document_revision, None)?;
    let now = unix_now_secs();
    let bundle = ctx
        .shared
        .services
        .governance
        .review_document_with_budget_policy(
            doc,
            policy.governance_monthly_budget_usd,
            None,
            waivers,
            now,
            false,
            false,
        )
        .map_err(ToolExecError::from_app_err)?;

    let mut rules_by_id = BTreeMap::new();
    let mut results = Vec::with_capacity(bundle.review.findings.len());
    for f in &bundle.review.findings {
        let sev = f.severity.as_str();
        let status = f.status.as_str();
        let pillar = f.pillar.as_str();
        let level = match sev {
            "critical" | "high" => "error",
            "medium" => "warning",
            _ => "note",
        };
        let title_clean = redact_chat_text(&f.title);
        let rationale_clean = redact_chat_text(&f.rationale);
        rules_by_id.entry(f.rule_id.clone()).or_insert_with(|| {
            json!({
                "id": f.rule_id,
                "name": title_clean,
                "shortDescription": { "text": title_clean },
                "fullDescription": { "text": rationale_clean },
                "defaultConfiguration": { "level": level },
                "properties": {
                    "pillar": pillar,
                    "severity": sev,
                    "rule_version": f.rule_version,
                }
            })
        });
        let kind = match status {
            "open" => "fail",
            "resolved" => "pass",
            "not_applicable" => "notApplicable",
            _ => "review",
        };
        let logical_locs: Vec<Value> = if f.affected_ids.is_empty() {
            vec![json!({
                "fullyQualifiedName": bundle.review.document_id,
                "kind": "architecture-document",
            })]
        } else {
            f.affected_ids
                .iter()
                .map(|id| json!({ "fullyQualifiedName": id, "kind": "aws-resource" }))
                .collect()
        };
        let mut props = json!({
            "finding_id": f.finding_id,
            "status": status,
            "pillar": pillar,
            "severity": sev,
            "autofix_available": f.autofix_available,
        });
        if let Some(waiver_id) = &f.active_waiver_id {
            props["active_waiver_id"] = json!(waiver_id);
        }
        let mut entry = json!({
            "ruleId": f.rule_id,
            "level": level,
            "kind": kind,
            "message": { "text": format!("[{}] {}: {}", f.finding_id, title_clean, rationale_clean) },
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": { "uri": format!("doc://{}", doc.meta.id) }
                },
                "logicalLocations": logical_locs,
            }],
            "properties": props
        });
        if status == "waived" {
            let justification = f
                .waiver_note
                .as_deref()
                .map(redact_chat_text)
                .unwrap_or_else(|| "Waived by policy waiver".to_string());
            let mut suppression = json!({
                "kind": "external",
                "status": "accepted",
                "justification": justification,
            });
            if let Some(waiver_id) = &f.active_waiver_id {
                suppression["properties"] = json!({ "waiver_id": waiver_id });
            }
            entry["suppressions"] = json!([suppression]);
        }
        results.push(entry);
    }

    let sarif_doc = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "prompt2aws",
                    "version": env!("CARGO_PKG_VERSION"),
                    "informationUri": env!("CARGO_PKG_REPOSITORY"),
                    "rules": rules_by_id.into_values().collect::<Vec<_>>(),
                }
            },
            "results": results,
            "properties": {
                "document_id": bundle.review.document_id,
                "document_revision": bundle.review.document_revision,
                "ruleset_hash": bundle.review.ruleset_hash,
                "guardrail_passed": bundle.review.guardrail_passed,
                "waived_count": bundle.review.summary.waived_count,
                "expired_waivers_count": bundle.review.summary.expired_waivers_count,
                "effective_monthly_budget_usd": bundle.budget_evaluation.effective_monthly_budget_usd,
                "estimate_status": bundle.budget_evaluation.estimate_status,
                "monthly_budget_estimate_enforced": bundle.budget_evaluation.monthly_budget_estimate_enforced,
                "monthly_budget_enforced": bundle.budget_evaluation.monthly_budget_enforced,
                "budget_evaluation": bundle.budget_evaluation,
            }
        }]
    });
    let bytes = serde_json::to_vec_pretty(&sarif_doc).map_err(|e| {
        ToolExecError::internal("SERIALIZE_ERROR", format!("SARIF serialize failed: {e}"))
    })?;
    let provenance = build_bundle_provenance(ctx, doc, "sarif", &bytes)?;
    Ok(BundledExportResult {
        format: "sarif".to_string(),
        bytes,
        provenance,
    })
}

pub(crate) fn export_zip_bundle_output(
    ctx: &McpExecutionContext,
    doc: &ArchitectureDocument,
    bundle_fmt: &str,
    theme: ThemePreset,
    scale: f32,
    strict_aws: bool,
    cancel: &dyn CancellationCheck,
) -> Result<BundledExportResult, ToolExecError> {
    if doc.pages.is_empty() {
        return Err(ToolExecError::invalid_input(
            "EXPORT_INVALID_INPUT",
            "document must contain at least one page for ZIP bundle export",
        ));
    }
    if doc.pages.len() > MAX_BUNDLE_PAGES {
        return Err(ToolExecError::invalid_input(
            "EXPORT_LIMIT_EXCEEDED",
            format!(
                "page count {} exceeds bundle limit {}",
                doc.pages.len(),
                MAX_BUNDLE_PAGES
            ),
        ));
    }
    let (page_fmt, ext) = if bundle_fmt == "png_zip" {
        if !scale.is_finite() || !(1.0..=4.0).contains(&scale) {
            return Err(ToolExecError::invalid_input(
                "UNSUPPORTED_OPTION",
                "png_zip scale factor must be finite and within 1.0..=4.0",
            ));
        }
        (ExportFormat::Png, "png")
    } else {
        (ExportFormat::Svg, "svg")
    };

    let snap = ctx.shared.services.catalog.snapshot();
    let exporter = ExportArchitectureService::new(&snap);
    let assets = ctx.shared.services.catalog.icon_asset_provider();

    let mut cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut total_bytes = 0usize;
    let mut total_pixels = 0u64;
    let mut manifest_pages = Vec::with_capacity(doc.pages.len());
    let mut warnings = Vec::new();
    let mut fidelity = ExportFidelity::Lossless;

    for (idx, page) in doc.pages.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(ToolExecError::cancelled());
        }
        let mut req = ExportArchitectureRequest {
            format: page_fmt,
            page_id: Some(page.id.clone()),
            theme,
            png_scale: scale,
            ..Default::default()
        };
        req.validator_options.strict_aws = strict_aws;
        let res = exporter
            .export_with_explicit_scale(doc, &req, Some(scale), &assets, cancel)
            .map_err(ToolExecError::from_app_err)?;
        total_bytes = total_bytes.saturating_add(res.output.bytes.len());
        if total_bytes > MAX_BUNDLE_UNCOMPRESSED_BYTES {
            return Err(ToolExecError::invalid_input(
                "EXPORT_LIMIT_EXCEEDED",
                "bundle uncompressed size exceeds 48 MiB limit",
            ));
        }
        if page_fmt == ExportFormat::Png {
            total_pixels =
                total_pixels.saturating_add(read_png_pixels(&res.output.bytes).unwrap_or(0));
            if total_pixels > MAX_BUNDLE_PNG_PIXELS {
                return Err(ToolExecError::invalid_input(
                    "EXPORT_LIMIT_EXCEEDED",
                    "bundle total PNG pixel count exceeds 64M limit",
                ));
            }
        }
        if res.output.fidelity == ExportFidelity::OpaquePreserved {
            fidelity = ExportFidelity::OpaquePreserved;
        }
        warnings.extend(res.output.warnings);
        let filename = format!(
            "page-{:02}-{}.{}",
            idx + 1,
            sanitize_slug(&page.name, &page.id),
            ext
        );
        writer
            .start_file(&filename, opts)
            .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;
        writer
            .write_all(&res.output.bytes)
            .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;
        manifest_pages.push(BundlePageEntry {
            page_id: page.id.clone(),
            page_name: page.name.clone(),
            filename,
            byte_len: res.output.bytes.len(),
        });
    }

    let topo_fp = fingerprint_topology(doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let full_fp = fingerprint_full(doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let manifest = json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "format": bundle_fmt,
        "pages": manifest_pages,
        "warnings": warnings,
        "fidelity": fidelity,
        "generated_by": format!("prompt2aws-mcp/{}", env!("CARGO_PKG_VERSION")),
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;
    if total_bytes.saturating_add(manifest_bytes.len()) > MAX_BUNDLE_UNCOMPRESSED_BYTES {
        return Err(ToolExecError::invalid_input(
            "EXPORT_LIMIT_EXCEEDED",
            "bundle uncompressed size exceeds 48 MiB limit",
        ));
    }
    writer
        .start_file("manifest.json", opts)
        .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;
    writer
        .write_all(&manifest_bytes)
        .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;
    writer
        .finish()
        .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;

    let zip_bytes = cursor.into_inner();
    let provenance = build_bundle_provenance(ctx, doc, bundle_fmt, &zip_bytes)?;
    Ok(BundledExportResult {
        format: bundle_fmt.to_string(),
        bytes: zip_bytes,
        provenance,
    })
}

fn build_bundle_provenance(
    ctx: &McpExecutionContext,
    doc: &ArchitectureDocument,
    asset_mode: &str,
    bytes: &[u8],
) -> Result<Value, ToolExecError> {
    let topo_fp = fingerprint_topology(doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let full_fp = fingerprint_full(doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let snap = ctx.shared.services.catalog.snapshot();
    let digest = Sha256::digest(bytes);
    Ok(json!({
        "exporter_version": EXPORTER_VERSION,
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "page_id": "all",
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "layout_version": 1u32,
        "options_hash": hex::encode(digest),
        "catalog_content_hash": snap.catalog().content_hash,
        "asset_mode": asset_mode,
        "icons_embedded": 0usize,
        "icons_fallback": 0usize,
    }))
}

fn read_png_pixels(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some(u64::from(w).saturating_mul(u64::from(h)))
}

fn sanitize_slug(raw: &str, fallback: &str) -> String {
    let mapped: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let collapsed = mapped
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let clipped: String = collapsed.chars().take(48).collect();
    if !clipped.is_empty() {
        return clipped;
    }
    let fb: String = fallback
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(48)
        .collect();
    if fb.is_empty() {
        "page".to_string()
    } else {
        fb
    }
}

pub(crate) fn parse_theme_preset(raw: Option<&str>) -> Result<ThemePreset, ToolExecError> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("aws_official" | "aws-official" | "default") => Ok(ThemePreset::AwsOfficial),
        Some("minimal_bw" | "minimal-bw") => Ok(ThemePreset::MinimalBw),
        Some("dark") => Ok(ThemePreset::Dark),
        Some(other) => Err(ToolExecError::invalid_input(
            "UNSUPPORTED_OPTION",
            format!("unknown theme preset '{other}'; expected aws_official, minimal_bw, or dark"),
        )),
    }
}

pub(crate) fn parse_edge_routing(raw: Option<&str>) -> Result<EdgeRoutingStyle, ToolExecError> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("orthogonal") => Ok(EdgeRoutingStyle::Orthogonal),
        Some("smooth_step" | "smooth-step") => Ok(EdgeRoutingStyle::SmoothStep),
        Some("bezier") => Ok(EdgeRoutingStyle::Bezier),
        Some("straight") => Ok(EdgeRoutingStyle::Straight),
        Some(other) => Err(ToolExecError::invalid_input(
            "UNSUPPORTED_OPTION",
            format!(
                "unknown edge_routing '{other}'; expected orthogonal, smooth_step, smooth-step, bezier, or straight"
            ),
        )),
    }
}

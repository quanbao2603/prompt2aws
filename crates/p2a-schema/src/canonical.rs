use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{error_codes, SchemaError};
use crate::layout::LayoutOverrides;
use crate::model::{ArchitectureDocument, ArchitecturePage, FlowDirection, Topology};
use crate::profiles::DocumentProfiles;
use crate::projection::PageProjections;

/// Normalizes `-0.0` to `0.0` so floating-point serialization is deterministic.
fn normalize_f64(v: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

fn normalize_opt_f64(opt: Option<f64>) -> Option<f64> {
    opt.map(normalize_f64)
}

fn normalize_json_value(value: &mut Value) {
    match value {
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if f == 0.0 && f.is_sign_negative() {
                    if let Some(zero) = serde_json::Number::from_f64(0.0) {
                        *n = zero;
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_json_value(item);
            }
        }
        Value::Object(map) => {
            for val in map.values_mut() {
                normalize_json_value(val);
            }
        }
        _ => {}
    }
}

fn canonicalize_page(page: &mut ArchitecturePage) {
    page.profiles.sort();
    page.profiles.dedup();

    page.topology.containers.sort_by(|a, b| a.id.cmp(&b.id));
    for c in &mut page.topology.containers {
        for v in c.metadata.values_mut() {
            normalize_json_value(v);
        }
        if let Some(iac) = &mut c.iac {
            for v in iac.custom_args.values_mut() {
                normalize_json_value(v);
            }
        }
    }

    page.topology.nodes.sort_by(|a, b| a.id.cmp(&b.id));
    for n in &mut page.topology.nodes {
        if let Some(cref) = &mut n.catalog_ref {
            cref.aliases.sort();
            cref.aliases.dedup();
        }
        for v in n.metadata.values_mut() {
            normalize_json_value(v);
        }
        for v in n.custom_data.values_mut() {
            normalize_json_value(v);
        }
        if let Some(iac) = &mut n.iac {
            for v in iac.custom_args.values_mut() {
                normalize_json_value(v);
            }
        }
        if let Some(pricing) = &mut n.pricing {
            pricing.quantity = normalize_opt_f64(pricing.quantity);
            for v in pricing.usage_profile.values_mut() {
                normalize_json_value(v);
            }
        }
        if let Some(sim) = &mut n.simulation {
            sim.latency_ms = normalize_opt_f64(sim.latency_ms);
            sim.failure_rate_pct = normalize_opt_f64(sim.failure_rate_pct);
            sim.cache_hit_rate_pct = normalize_opt_f64(sim.cache_hit_rate_pct);
            sim.requests_per_second = normalize_opt_f64(sim.requests_per_second);
            sim.endpoints.sort_by(|a, b| a.id.cmp(&b.id));
        }
    }

    page.topology.edges.sort_by(|a, b| a.id.cmp(&b.id));
    page.topology.annotations.sort_by(|a, b| a.id.cmp(&b.id));

    page.layout_overrides.layers.sort_by(|a, b| a.id.cmp(&b.id));
    for ov in page.layout_overrides.containers.values_mut() {
        ov.x = normalize_opt_f64(ov.x);
        ov.y = normalize_opt_f64(ov.y);
        ov.w = normalize_opt_f64(ov.w);
        ov.h = normalize_opt_f64(ov.h);
    }
    for ov in page.layout_overrides.nodes.values_mut() {
        ov.x = normalize_opt_f64(ov.x);
        ov.y = normalize_opt_f64(ov.y);
        ov.w = normalize_opt_f64(ov.w);
        ov.h = normalize_opt_f64(ov.h);
    }
    for ov in page.layout_overrides.annotations.values_mut() {
        ov.x = normalize_opt_f64(ov.x);
        ov.y = normalize_opt_f64(ov.y);
        ov.w = normalize_opt_f64(ov.w);
        ov.h = normalize_opt_f64(ov.h);
    }
    for ov in page.layout_overrides.edges.values_mut() {
        if let Some(p) = &mut ov.source_port {
            p.offset = normalize_f64(p.offset);
        }
        if let Some(p) = &mut ov.target_port {
            p.offset = normalize_f64(p.offset);
        }
        for pt in &mut ov.waypoints {
            pt.x = normalize_f64(pt.x);
            pt.y = normalize_f64(pt.y);
        }
        if let Some(offset) = &mut ov.label_offset {
            offset.x = normalize_f64(offset.x);
            offset.y = normalize_f64(offset.y);
        }
    }

    if let Some(drawio) = &mut page.projections.drawio {
        drawio
            .opaque_cells
            .sort_by(|a, b| a.cell_id.cmp(&b.cell_id));
        drawio
            .opaque_pages
            .sort_by(|a, b| a.page_id.cmp(&b.page_id));
        drawio.warnings.sort_by(|a, b| {
            (&a.code, &a.cell_id, &a.message).cmp(&(&b.code, &b.cell_id, &b.message))
        });
    }
}

/// Returns a deterministic canonical clone of an `ArchitectureDocument`.
/// Entities are sorted by stable ID, map keys are ordered (`BTreeMap`), and `-0.0` is normalized.
pub fn canonicalize_document(doc: &ArchitectureDocument) -> ArchitectureDocument {
    let mut out = doc.clone();
    out.meta.tags.sort();
    out.meta.tags.dedup();
    for page in &mut out.pages {
        canonicalize_page(page);
    }
    if let Some(iac) = &mut out.profiles.iac {
        for v in iac.variables.values_mut() {
            normalize_json_value(v);
        }
    }
    for v in out.extensions.values_mut() {
        normalize_json_value(v);
    }
    out
}

fn sha256_of_serializable<T: Serialize>(value: &T) -> Result<String, SchemaError> {
    let bytes = serde_json::to_vec(value).map_err(|err| SchemaError::Serialization {
        code: error_codes::PARSE_JSON_FAILED,
        message: err.to_string(),
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(format!("sha256:{}", hex::encode(hasher.finalize())))
}

#[derive(Serialize)]
struct TopologyPageProjection<'a> {
    id: &'a str,
    name: &'a str,
    direction: FlowDirection,
    profiles: &'a [String],
    topology: &'a Topology,
}

#[derive(Serialize)]
struct TopologyFingerprintInput<'a> {
    schema_version: u32,
    pages: Vec<TopologyPageProjection<'a>>,
    profiles: &'a DocumentProfiles,
    extensions: &'a std::collections::BTreeMap<String, Value>,
}

#[derive(Serialize)]
struct LayoutPageProjection<'a> {
    id: &'a str,
    layout_overrides: &'a LayoutOverrides,
}

#[derive(Serialize)]
struct FullPageProjection<'a> {
    id: &'a str,
    name: &'a str,
    direction: FlowDirection,
    profiles: &'a [String],
    topology: &'a Topology,
    layout_overrides: &'a LayoutOverrides,
    projections: &'a PageProjections,
}

#[derive(Serialize)]
struct FullFingerprintInput<'a> {
    schema_version: u32,
    pages: Vec<FullPageProjection<'a>>,
    profiles: &'a DocumentProfiles,
    extensions: &'a std::collections::BTreeMap<String, Value>,
}

/// Computes a deterministic SHA-256 fingerprint over canonical semantic topology only.
/// Unaffected by `layout_overrides`, formatting/whitespace, YAML vs JSON, or `document_revision`.
pub fn fingerprint_topology(doc: &ArchitectureDocument) -> Result<String, SchemaError> {
    let canonical = canonicalize_document(doc);
    let input = TopologyFingerprintInput {
        schema_version: canonical.schema_version,
        pages: canonical
            .pages
            .iter()
            .map(|p| TopologyPageProjection {
                id: &p.id,
                name: &p.name,
                direction: p.direction,
                profiles: &p.profiles,
                topology: &p.topology,
            })
            .collect(),
        profiles: &canonical.profiles,
        extensions: &canonical.extensions,
    };
    sha256_of_serializable(&input)
}

/// Computes a deterministic SHA-256 fingerprint over canonical `layout_overrides` only.
pub fn fingerprint_layout(doc: &ArchitectureDocument) -> Result<String, SchemaError> {
    let canonical = canonicalize_document(doc);
    let pages: Vec<LayoutPageProjection<'_>> = canonical
        .pages
        .iter()
        .map(|p| LayoutPageProjection {
            id: &p.id,
            layout_overrides: &p.layout_overrides,
        })
        .collect();
    sha256_of_serializable(&pages)
}

/// Computes a deterministic SHA-256 fingerprint over topology, layout overrides, and projections.
pub fn fingerprint_full(doc: &ArchitectureDocument) -> Result<String, SchemaError> {
    let canonical = canonicalize_document(doc);
    let input = FullFingerprintInput {
        schema_version: canonical.schema_version,
        pages: canonical
            .pages
            .iter()
            .map(|p| FullPageProjection {
                id: &p.id,
                name: &p.name,
                direction: p.direction,
                profiles: &p.profiles,
                topology: &p.topology,
                layout_overrides: &p.layout_overrides,
                projections: &p.projections,
            })
            .collect(),
        profiles: &canonical.profiles,
        extensions: &canonical.extensions,
    };
    sha256_of_serializable(&input)
}

/// Serializes a document deterministically to canonical YAML.
pub fn to_canonical_yaml(doc: &ArchitectureDocument) -> Result<String, SchemaError> {
    let canonical = canonicalize_document(doc);
    let opts = serde_saphyr::ser_options! {
        yaml_12: true,
        no_lang_directive: true,
    };
    serde_saphyr::to_string_with_options(&canonical, opts).map_err(|err| {
        SchemaError::Serialization {
            code: error_codes::PARSE_YAML_FAILED,
            message: err.to_string(),
        }
    })
}

/// Serializes a document deterministically to canonical pretty JSON.
pub fn to_canonical_json(doc: &ArchitectureDocument) -> Result<String, SchemaError> {
    let canonical = canonicalize_document(doc);
    serde_json::to_string_pretty(&canonical).map_err(|err| SchemaError::Serialization {
        code: error_codes::PARSE_JSON_FAILED,
        message: err.to_string(),
    })
}

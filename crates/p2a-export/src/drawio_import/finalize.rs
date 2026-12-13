use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::projection::{
    DrawioCompression, DrawioProjection, ExportFidelity, OpaqueCell, PageProjections,
    ProjectionWarning,
};
use p2a_schema::{
    Annotation, ArchitectureDocument, ArchitecturePage, Container, ContainerKind, DocumentMeta,
    Edge, FlowDirection, Node, Topology,
};

use crate::error::export_error_codes;
use crate::report::{ExportWarning, ImportSummary};

use super::xml_parser::attr;
use super::DrawioImportOptions;

#[derive(Default)]
pub(super) struct AssemblyState {
    pub containers: Vec<Container>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub annotations: Vec<Annotation>,
    pub overrides: LayoutOverrides,
    pub opaque_cells: Vec<OpaqueCell>,
    pub projection_warnings: Vec<ProjectionWarning>,
    pub summary: ImportSummary,
    pub used_ids: BTreeSet<String>,
    pub raw_to_canonical: BTreeMap<String, String>,
    pub container_kind_by_raw: BTreeMap<String, ContainerKind>,
    pub abs_origin: BTreeMap<String, (f64, f64)>,
    pub pending_ann_attach: Vec<(usize, String)>,
}

pub(super) fn build_import_warnings(
    opaque_cells: &[OpaqueCell],
    projection_warnings: &[ProjectionWarning],
) -> Vec<ExportWarning> {
    let mut warnings = Vec::new();
    if !opaque_cells.is_empty() {
        warnings.push(ExportWarning::warning(
            export_error_codes::UNSUPPORTED_CAPABILITY,
            None,
            format!(
                "{} Draw.io cell(s) could not be mapped and were preserved as opaque",
                opaque_cells.len()
            ),
        ));
        for w in projection_warnings {
            warnings.push(ExportWarning {
                code: w.code.clone(),
                severity: w.severity,
                element_id: w.cell_id.clone(),
                message: w.message.clone(),
            });
        }
    }
    warnings
}

pub(super) fn build_import_document(
    raw: &str,
    source_fp: String,
    compression: DrawioCompression,
    fidelity: ExportFidelity,
    options: &DrawioImportOptions,
    state: AssemblyState,
) -> ArchitectureDocument {
    let page = ArchitecturePage {
        id: "page_main".to_string(),
        name: options.page_name.clone(),
        direction: FlowDirection::Lr,
        profiles: Vec::new(),
        topology: Topology {
            containers: state.containers,
            nodes: state.nodes,
            edges: state.edges,
            annotations: state.annotations,
        },
        layout_overrides: state.overrides,
        projections: PageProjections {
            drawio: Some(DrawioProjection {
                format: "drawio-mxfile".to_string(),
                source_version: attr(raw, "version").map(str::to_string),
                projection_schema_version: 1,
                source_fingerprint: Some(source_fp),
                compression,
                fidelity: Some(fidelity),
                warnings: state.projection_warnings,
                opaque_cells: state.opaque_cells,
                opaque_pages: Vec::new(),
            }),
        },
    };

    ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: options.document_id.clone(),
            title: format!("Imported from Draw.io ({})", options.page_name),
            description: None,
            default_region: None,
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["imported".to_string(), "drawio".to_string()],
        },
        pages: vec![page],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

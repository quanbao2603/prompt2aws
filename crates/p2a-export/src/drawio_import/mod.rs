//! Draw.io `mxfile` importer with XXE / deflate-bomb defenses.
//!
//! Supports both `plain_xml` and `deflate_base64` payloads. Every cell that cannot be
//! mapped back to canonical topology is preserved verbatim in
//! `projections.drawio.opaque_cells`, accompanied by a `ProjectionWarning`. Importing
//! never overwrites an open document: the result is always a preview.

mod assemble;
mod decode;
mod finalize;
mod style_infer;
mod xml_parser;

use crate::error::ExportError;
use crate::report::ImportOutput;

use self::assemble::assemble_import_output;
use self::decode::extract_graph_model;
use self::xml_parser::parse_cells;

/// Hard input-size ceilings (AGENTS.md §12 / phase-3 §3.3).
pub const MAX_DRAWIO_INPUT_BYTES: usize = 20 * 1024 * 1024;
/// Maximum expanded size for `deflate_base64` payloads (zip-bomb defense).
pub const MAX_DRAWIO_INFLATED_BYTES: usize = 32 * 1024 * 1024;
/// Default maximum number of `<mxCell>` elements parsed during Draw.io import (anti-DoS budget).
pub const DEFAULT_MAX_DRAWIO_CELLS: usize = 50_000;

/// Options controlling Draw.io import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawioImportOptions {
    /// Document id assigned to the produced document.
    pub document_id: String,
    /// Page name assigned to the produced document.
    pub page_name: String,
    /// Hard upper bound on parsed `<mxCell>` elements before aborting with `ExportError::LimitExceeded`.
    pub max_cells: usize,
}

impl Default for DrawioImportOptions {
    fn default() -> Self {
        Self {
            document_id: "imported-drawio".to_string(),
            page_name: "Page-1".to_string(),
            max_cells: DEFAULT_MAX_DRAWIO_CELLS,
        }
    }
}

/// Imports a Draw.io `.drawio` / `.xml` payload into a canonical preview document.
///
/// The returned document always has `requires_approval = true`; callers must obtain
/// explicit user approval before persisting it (AGENTS.md §8).
pub fn import_drawio(
    bytes: &[u8],
    options: &DrawioImportOptions,
) -> Result<ImportOutput, ExportError> {
    if bytes.len() > MAX_DRAWIO_INPUT_BYTES {
        return Err(ExportError::LimitExceeded {
            limit: "drawio_input_bytes",
            actual: bytes.len(),
            max: MAX_DRAWIO_INPUT_BYTES,
        });
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| ExportError::DecodeFailed {
        reason: "Draw.io input is not valid UTF-8".to_string(),
    })?;

    let (graph, compression) = extract_graph_model(raw)?;
    let cells = parse_cells(&graph, options.max_cells)?;
    Ok(assemble_import_output(
        raw,
        bytes,
        &cells,
        compression,
        options,
    ))
}

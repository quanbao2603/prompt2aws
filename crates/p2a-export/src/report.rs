use p2a_layout::LayoutResult;
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{fingerprint_topology, ArchitectureDocument, Severity};
use serde::{Deserialize, Serialize};

use crate::error::ExportError;

/// Verifies that `layout` matches `doc`'s canonical topology fingerprint before exporting.
pub(crate) fn verify_layout_matches_document(
    doc: &ArchitectureDocument,
    layout: &LayoutResult,
) -> Result<(), ExportError> {
    let actual_fp = fingerprint_topology(doc).map_err(|err| ExportError::InvalidInput {
        reason: format!("failed to compute document fingerprint: {err}"),
    })?;
    if !layout.topology_fingerprint.is_empty() && layout.topology_fingerprint != actual_fp {
        return Err(ExportError::LayoutMismatch {
            reason: format!(
                "layout topology_fingerprint '{}' does not match document '{}'",
                layout.topology_fingerprint, actual_fp
            ),
        });
    }
    Ok(())
}

/// Deterministic provenance block carried by every export/import artifact
/// (AGENTS.md §13.3 / phase-3 gate). No wall-clock timestamps are included so
/// golden snapshots remain byte-stable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetProvenance {
    pub exporter_version: String,
    pub document_id: String,
    pub document_revision: u64,
    pub page_id: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layout_version: u32,
    pub options_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_content_hash: Option<String>,
    pub asset_mode: String,
    pub icons_embedded: usize,
    pub icons_fallback: usize,
}

/// Warning emitted by the exporter/importer with a stable code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportWarning {
    pub code: String,
    pub severity: Severity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_id: Option<String>,
    pub message: String,
}

impl ExportWarning {
    pub fn warning(
        code: impl Into<String>,
        element_id: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            severity: Severity::Warning,
            element_id,
            message: message.into(),
        }
    }
}

/// Machine-readable export result, identical for every output format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportOutput {
    /// Enum name of the produced format (`svg` | `png` | `drawio` | `mermaid`).
    pub format: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub fidelity: ExportFidelity,
    pub provenance: AssetProvenance,
    pub warnings: Vec<ExportWarning>,
}

impl ExportOutput {
    /// UTF-8 view of the produced bytes (fails for binary formats such as PNG).
    pub fn as_str(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.bytes)
    }

    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    pub fn has_warning(&self, code: &str) -> bool {
        self.warnings.iter().any(|w| w.code == code)
    }
}

/// Classification of what the importer recovered from a foreign diagram.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportSummary {
    pub containers_mapped: usize,
    pub nodes_mapped: usize,
    pub edges_mapped: usize,
    pub opaque_cells_preserved: usize,
    pub opaque_pages_preserved: usize,
    pub cells_skipped: usize,
}

/// Result of importing a Draw.io document: always a preview, never an overwrite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportOutput {
    pub document: ArchitectureDocument,
    pub fidelity: ExportFidelity,
    pub summary: ImportSummary,
    pub warnings: Vec<ExportWarning>,
    /// Importing is never destructive by itself; callers must obtain approval
    /// before persisting (AGENTS.md §8).
    pub requires_approval: bool,
}

impl ImportOutput {
    pub fn has_warning(&self, code: &str) -> bool {
        self.warnings.iter().any(|w| w.code == code)
    }
}

/// Severity re-export used by format-specific reporters.
pub type WarningSeverity = Severity;

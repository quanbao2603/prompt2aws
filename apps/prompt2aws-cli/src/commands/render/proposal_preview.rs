//! `--proposal <PID>` loader, `RenderTargetArgs`, and multi-format `--format svg,png` helpers
//! for `prompt2aws render` (`C-P1-3`, `C-P1-4`).

use std::path::{Path, PathBuf};

use clap::Args;
use p2a_schema::ArchitectureDocument;

use super::formats::CliExportFormat;
use crate::commands::input::InputTarget;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliDbState, CliWorkspaceReadAccess as _};

/// Render target supporting `<FILE>`, `-` (stdin), `--doc <ID>`, or `--proposal <PID>` (`C-P1-3`).
#[derive(Debug, Clone, Args)]
pub struct RenderTargetArgs {
    /// Path to `.p2a.yaml` / `.p2a.json` document, or `-` for bounded stdin (<= 4 MiB).
    #[arg(
        value_name = "FILE",
        required_unless_present_any = ["doc", "proposal"],
        conflicts_with_all = ["doc", "proposal"]
    )]
    pub file: Option<PathBuf>,
    /// Document ID in the local workspace SQLite database.
    #[arg(long, value_name = "ID", conflicts_with_all = ["file", "proposal"])]
    pub doc: Option<String>,
    /// Pending proposal ID in workspace SQLite DB to preview/render before approval (`C-P1-3`).
    #[arg(long, value_name = "PID", conflicts_with_all = ["file", "doc"])]
    pub proposal: Option<String>,
}

pub enum ResolvedRenderTarget<'a> {
    Input(InputTarget<'a>),
    Proposal(&'a str),
}

impl RenderTargetArgs {
    pub fn resolve(&self) -> Result<ResolvedRenderTarget<'_>, CliFailure> {
        if let Some(pid) = self.proposal.as_deref() {
            let trimmed = pid.trim();
            if trimmed.is_empty() {
                return Err(CliFailure::usage("--proposal <PID> must not be empty"));
            }
            return Ok(ResolvedRenderTarget::Proposal(trimmed));
        }
        crate::commands::input::resolve_input_target(self.file.as_deref(), self.doc.as_deref())
            .map(ResolvedRenderTarget::Input)
    }
}

/// Loads `proposed_document` for a pending or terminal proposal via `ReadExisting`.
pub(crate) fn load_proposal_preview_document(
    proposal_id: &str,
    global: &GlobalCliArgs,
) -> Result<ArchitectureDocument, CliFailure> {
    let ro = composition_builders::build_read_only_runtime(global)?;
    match ro.db_state() {
        CliDbState::Ready { .. } | CliDbState::InMemory => {}
        CliDbState::NotInitialized => {
            return Err(CliFailure::runtime(format!(
                "proposal '{proposal_id}' not found (workspace database not initialized)"
            )));
        }
        CliDbState::MigrationRequired { current, expected } => {
            return Err(CliFailure::runtime(format!(
                "database schema v{current} requires migration to v{expected}"
            )));
        }
        CliDbState::FutureMigration { current, expected } => {
            return Err(CliFailure::runtime(format!(
                "database schema v{current} is newer than supported v{expected}"
            )));
        }
    }
    let now = unix_now_secs();
    let bundle = ro
        .workspace_read_services()
        .preview_mcp_proposal_workspace(None, proposal_id, now)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    bundle.proposed_document.ok_or_else(|| {
        CliFailure::runtime(format!(
            "proposal '{proposal_id}' (kind={}) does not carry a renderable document preview",
            bundle.preview_kind
        ))
    })
}

pub(crate) fn derive_multi_format_out_path(base_out: &Path, fmt: CliExportFormat) -> PathBuf {
    let ext = match fmt {
        CliExportFormat::Svg => "svg",
        CliExportFormat::Png => "png",
        CliExportFormat::Pdf | CliExportFormat::PdfMultipage => "pdf",
        CliExportFormat::Drawio | CliExportFormat::DrawioMultipage => "drawio",
        CliExportFormat::Mermaid => "mmd",
        CliExportFormat::Yaml => "p2a.yaml",
        CliExportFormat::Json => "p2a.json",
        CliExportFormat::SvgZip => "svg.zip",
        CliExportFormat::PngZip => "png.zip",
    };
    let stem = base_out
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("architecture");
    let fname = format!("{stem}.{ext}");
    match base_out.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.join(fname),
        _ => PathBuf::from(fname),
    }
}

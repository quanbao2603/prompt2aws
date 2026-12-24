//! Shared CI/CD drift-sync enums and diagram/doc loader for `sync` and `sync_apply`.

use std::path::Path;

use clap::ValueEnum;
use p2a_application::DriftSyncDirection;
use p2a_schema::ArchitectureDocument;

use crate::commands::input::InputTarget;
use crate::commands::output::load_document_with_global;
use crate::commands::{CliFailure, GlobalCliArgs};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SyncDirectionArg {
    DiagramToIac,
    IacToDiagram,
}

impl SyncDirectionArg {
    pub(crate) fn to_app_direction(self) -> DriftSyncDirection {
        match self {
            Self::DiagramToIac => DriftSyncDirection::DiagramToIac,
            Self::IacToDiagram => DriftSyncDirection::IacToDiagram,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum DriftPolicyArg {
    #[default]
    #[value(name = "manual_approval_merge", alias = "manual-approval-merge")]
    ManualApprovalMerge,
    #[value(name = "diagram_first", alias = "diagram-first")]
    DiagramFirst,
    #[value(name = "terraform_first", alias = "terraform-first")]
    TerraformFirst,
    #[value(name = "cloud_account_first", alias = "cloud-account-first")]
    CloudAccountFirst,
}

impl DriftPolicyArg {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ManualApprovalMerge => "manual_approval_merge",
            Self::DiagramFirst => "diagram_first",
            Self::TerraformFirst => "terraform_first",
            Self::CloudAccountFirst => "cloud_account_first",
        }
    }
}

pub(crate) fn load_diagram_or_doc(
    diagram: Option<&Path>,
    doc: Option<&str>,
    global: &GlobalCliArgs,
) -> Result<ArchitectureDocument, CliFailure> {
    if let Some(id) = doc {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return Err(CliFailure::runtime("--doc <ID> must not be empty"));
        }
        return load_document_with_global(InputTarget::Doc(trimmed), global);
    }
    let path = diagram
        .ok_or_else(|| CliFailure::runtime("expected either --diagram <FILE|-> or --doc <ID>"))?;
    if path.as_os_str() == "-" {
        load_document_with_global(InputTarget::Stdin, global)
    } else {
        load_document_with_global(InputTarget::File(path), global)
    }
}

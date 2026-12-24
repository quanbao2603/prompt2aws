//! Approved AI proposal commit & long-spec coordinator services (`S2-3`, `B7-C07`).

pub(crate) mod document_import;
pub(crate) mod long_spec_runs;
pub(crate) mod proposal_commit;

pub use document_import::{
    DocumentImportService, ImportYamlOrJsonOutcome, ImportYamlOrJsonRequest,
};
pub use long_spec_runs::{AiLongSpecRunConfig, AiLongSpecRunCoordinator};
pub use proposal_commit::{ProposalBaseDocService, ProposalCommitService};

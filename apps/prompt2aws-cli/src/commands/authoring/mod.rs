//! `init`, `validate`, `patch`, and `import`/`export-json-schema` authoring subcommands.

mod import_export;
mod init;
mod patch;
mod validate;
mod validate_batch;

use crate::commands::{CliFailure, GlobalCliArgs};
use import_export::{run_export_json_schema, run_import};
use init::run_init;
use patch::{run_auto_layout, run_patch};
use validate::{run_fingerprint, run_format, run_validate};

pub use import_export::{ExportJsonSchemaArgs, ImportCommands};
pub use init::InitArgs;
pub use patch::{AutoLayoutArgs, PatchArgs};
pub use validate::{FingerprintArgs, FormatArgs, ValidateArgs};

/// Unified authoring subcommand envelope dispatched by `main.rs`.
pub(crate) enum AuthoringCommand {
    Validate(ValidateArgs),
    Patch(PatchArgs),
    AutoLayout(AutoLayoutArgs),
    Fingerprint(FingerprintArgs),
    Format(FormatArgs),
    ExportJsonSchema(ExportJsonSchemaArgs),
    Import(ImportCommands),
    Init(InitArgs),
}

/// Dispatches all authoring CLI subcommands through a single narrow entrypoint.
pub(crate) fn run_authoring(
    command: AuthoringCommand,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    match command {
        AuthoringCommand::Validate(args) => run_validate(args, global, tokio_rt),
        AuthoringCommand::Patch(args) => run_patch(args, global),
        AuthoringCommand::AutoLayout(args) => run_auto_layout(args, global),
        AuthoringCommand::Fingerprint(args) => run_fingerprint(args, global),
        AuthoringCommand::Format(args) => run_format(args, global),
        AuthoringCommand::ExportJsonSchema(args) => run_export_json_schema(args),
        AuthoringCommand::Import(command) => run_import(command, global),
        AuthoringCommand::Init(args) => run_init(args, global),
    }
}

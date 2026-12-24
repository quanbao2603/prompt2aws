//! `iac` (`list`, `generate`, `validate`, `import`) and `sync` (`diff`, `propose`, `apply`) subcommands.

mod iac_cmd;
mod iac_list;
mod sync;
mod sync_apply;
mod sync_types;
mod terraform;

pub use iac_cmd::{
    read_source_concat_bounded, run_iac, run_iac_import_args, IacCommands, IacImportRequest,
    IacSourceKindArg,
};
pub use sync::{run_sync, SyncCommands};
pub use terraform::{run_terraform, TerraformArgs};

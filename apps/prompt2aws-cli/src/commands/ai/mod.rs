//! `ai` subcommands: `generate`, `edit`, `ask`, `distill`, `spec`, and vision helpers.

mod ask;
mod commit;
mod distill;
mod generate_edit;
mod long_spec;
mod spec;
mod vision_image;
mod vision_score;

pub use ask::{run_ask, AskArgs};
pub use distill::{run_distill, DistillArgs};
pub use generate_edit::{run_edit, run_generate, EditArgs, GenerateArgs};
pub use long_spec::CommonAiArgs;
pub use spec::{run_spec, SpecArgs};
pub use vision_score::{run_vision_score, VisionScoreArgs};

pub(crate) use commit::{
    emit_ai_dry_run_preview, handle_ai_preview_output, AiPreviewCommitContext,
};
pub(crate) use long_spec::{
    resolve_cli_prompt, resolve_provider_opts, CliProviderResolveRequest, SpecModeArg,
};
pub(crate) use vision_image::load_cli_image_attachment;

#[cfg(test)]
#[path = "ai_controls_test.rs"]
mod ai_controls_test;

//! `completions` shell autocomplete script generator (`C2-1`).
//!
//! Strictly `ComputeOnly`: zero workspace/DB/catalog disk access and zero network calls.

use std::io;

use clap::Command;
use clap_complete::Shell;

use crate::commands::CliFailure;

/// Generates shell completion script for `prompt2aws` to `stdout`.
pub fn run_completions(shell: Shell, mut cmd: Command) -> Result<(), CliFailure> {
    let mut stdout = io::stdout().lock();
    generate_completions_to_writer(shell, &mut cmd, &mut stdout);
    Ok(())
}

/// Writes completion script for `shell` into `writer` (pure helper for unit tests).
pub fn generate_completions_to_writer<W: io::Write>(
    shell: Shell,
    cmd: &mut Command,
    writer: &mut W,
) {
    clap_complete::generate(shell, cmd, "prompt2aws", writer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory as _;

    #[derive(clap::Parser)]
    #[command(name = "prompt2aws")]
    struct ProbeCli {
        #[command(subcommand)]
        sub: ProbeSub,
    }

    #[derive(clap::Subcommand)]
    enum ProbeSub {
        Render,
        Validate,
        Completions {
            #[arg(value_enum)]
            shell: Shell,
        },
    }

    #[test]
    fn generates_non_empty_completions_for_all_shells() {
        for shell in [
            Shell::Bash,
            Shell::Zsh,
            Shell::Fish,
            Shell::PowerShell,
            Shell::Elvish,
        ] {
            let mut buf = Vec::new();
            let mut cmd = ProbeCli::command();
            generate_completions_to_writer(shell, &mut cmd, &mut buf);
            let text = String::from_utf8(buf).unwrap_or_default();
            assert!(!text.is_empty(), "empty completion output for {shell:?}");
            assert!(text.contains("prompt2aws"));
            assert!(text.contains("render"));
            assert!(text.contains("validate"));
        }
    }
}

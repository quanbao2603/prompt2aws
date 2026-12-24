//! TTY-only interactive first-run wizard (`prompt2aws setup`) (`P2-2`).
//!
//! Refuses/skips cleanly in non-TTY CI environments without mutating workspace state.
//! Guides sequentially through: icon cache check -> BYOK / global model hint ->
//! `.prompt2aws/mcp-policy.yaml` init -> MCP client snippet -> `doctor`.

use std::io::{self, BufRead, IsTerminal, Write};

use clap::Args;
use p2a_application::{
    render_policy_preset_yaml, WorkspacePolicyPreset, WORKSPACE_POLICY_REL_PATH,
};

use super::doctor::{run_doctor, DoctorArgs};
use super::icons::{run_icons, IconsCommands};
use super::mcp_config::{run_mcp_config, McpConfigArgs};
use super::mcp_config_clients::McpClientPreset;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _, CliWorkspaceReadAccess as _};

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Target MCP client preset for config generation (default: cursor).
    #[arg(long, value_enum, default_value_t = McpClientPreset::Cursor)]
    pub client: McpClientPreset,
    /// Skip interactive confirmation and report readiness checks only (fails in non-TTY unless --check).
    #[arg(long)]
    pub check: bool,
}

fn prompt_yes_no(question: &str, default_yes: bool) -> Result<bool, CliFailure> {
    let hint = if default_yes { "[Y/n]" } else { "[y/N]" };
    print!("{question} {hint}: ");
    io::stdout()
        .flush()
        .map_err(|e| CliFailure::runtime(format!("stdout flush error: {e}")))?;
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| CliFailure::runtime(format!("stdin read error: {e}")))?;
    let trimmed = line.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok(default_yes);
    }
    Ok(matches!(trimmed.as_str(), "y" | "yes"))
}

pub fn run_setup(
    args: SetupArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.check {
        return run_doctor(
            DoctorArgs {
                json: false,
                fix: false,
                yes: false,
            },
            global,
        );
    }

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(CliFailure::usage(
            "SETUP_REQUIRES_TTY: `prompt2aws setup` is an interactive wizard and cannot run in non-TTY CI; workspace left untouched",
        )
        .with_error_code("SETUP_REQUIRES_TTY")
        .with_hint("Use explicit non-interactive commands: `icons update`, `auth set`, `policy init --preset strict-readonly`, `mcp-config`, and `doctor`.")
        .with_next_command("prompt2aws doctor"));
    }

    println!("=== prompt2aws interactive first-run setup ===");

    // Step 1: Icon cache check / optional offline or online update.
    let ro = composition_builders::build_read_only_runtime(global)?;
    if !ro.read_services().catalog_summary().offline_rendering_ready {
        println!("[1/5] Local AWS SVG icon cache not populated (running on embedded metadata).");
        if prompt_yes_no("  Sync official AWS icons cache now?", false)? {
            run_icons(
                IconsCommands::Update {
                    archive: None,
                    url: None,
                    json: false,
                },
                global,
                tokio_rt,
            )?;
        }
    } else {
        println!("[1/5] Local AWS SVG icon cache is ready.");
    }

    // Step 2: AI provider & model check.
    let byok = ro.workspace_read_services().byok_status();
    if !byok.providers.is_ready("openai")
        && !byok.providers.is_ready("gemini")
        && !byok.providers.is_ready("bedrock")
    {
        println!("[2/5] No cloud BYOK key detected in keyring/environment.");
        println!("      Run `prompt2aws auth set openai` or `prompt2aws models add --global ...` later to configure AI synthesis.");
    } else {
        println!("[2/5] AI provider credential detected.");
    }

    // Step 3: Workspace `.prompt2aws/mcp-policy.yaml`.
    if !ro.workspace_dir().join(WORKSPACE_POLICY_REL_PATH).exists() {
        if prompt_yes_no(
            "[3/5] Initialize recommended read-only `.prompt2aws/mcp-policy.yaml`?",
            true,
        )? {
            let yaml = render_policy_preset_yaml(
                WorkspacePolicyPreset::StrictReadonly,
                prompt2aws_mcp::shared_policy_tool_catalog(),
            )
            .map_err(|err| CliFailure::from_application_error(&err))?;
            let writer = composition_builders::build_output_writer(global)?;
            let path =
                writer.write_workspace_cli_config(WORKSPACE_POLICY_REL_PATH, yaml.as_bytes())?;
            println!("      Wrote '{}'.", path.display());
        }
    } else {
        println!("[3/5] Found existing '.prompt2aws/mcp-policy.yaml'.");
    }

    // Step 4: MCP client snippet preview.
    if prompt_yes_no(
        &format!(
            "[4/5] Print ready-to-paste MCP config for '{}'?",
            args.client.as_str()
        ),
        true,
    )? {
        run_mcp_config(
            McpConfigArgs {
                client: args.client,
                transport: Default::default(),
                read_only: false,
                toolsets: None,
                profile: None,
                binary_path: None,
                enable_mcp_apps: false,
                max_active: None,
                deadline_secs: None,
                verify: false,
            },
            global,
        )?;
    }

    // Step 5: Final doctor verification.
    println!("[5/5] Running environment & workspace diagnostics...");
    run_doctor(
        DoctorArgs {
            json: false,
            fix: false,
            yes: false,
        },
        global,
    )
}

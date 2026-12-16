//! Optional workspace `.prompt2aws/cli-config.yaml` + user `config.toml` defaults,
//! `models set-default`, and canonical `SampleKeyArg` (`C-P1-2`).
//!
//! All directory creation and atomic file writes delegate to `CliOutputWriter` / `composition.rs`
//! (Gate 4A compliant: zero `fs::write`/`create_dir`/`OpenOptions` in `commands/`).

use std::collections::BTreeSet;

use clap::{Args, ValueEnum};

use crate::commands::models_global::find_global_profile;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliReadAccess, CliWorkspaceReadAccess as _};

pub const CLI_CONFIG_REL_PATH: &str = ".prompt2aws/cli-config.yaml";
pub const MAX_CLI_CONFIG_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum SampleKeyArg {
    #[default]
    #[value(name = "blank", alias = "new", alias = "empty")]
    Blank,
    #[value(name = "aws_workload_discovery", alias = "golden1", alias = "aws")]
    AwsWorkloadDiscovery,
    #[value(name = "ha_three_tier", alias = "three_tier")]
    HaThreeTier,
    #[value(name = "event_driven_eda", alias = "eda", alias = "event_driven")]
    EventDrivenEda,
    #[value(name = "logical_architecture", alias = "golden2", alias = "logical")]
    LogicalArchitecture,
    #[value(name = "shorthand_single_page", alias = "golden3", alias = "shorthand")]
    ShorthandSinglePage,
    #[value(
        name = "serverless_incident_remediation",
        alias = "serverless_remediation",
        alias = "incident_remediation"
    )]
    ServerlessIncidentRemediation,
}

impl SampleKeyArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blank => "blank",
            Self::AwsWorkloadDiscovery => "aws_workload_discovery",
            Self::HaThreeTier => "ha_three_tier",
            Self::EventDrivenEda => "event_driven_eda",
            Self::LogicalArchitecture => "logical_architecture",
            Self::ShorthandSinglePage => "shorthand_single_page",
            Self::ServerlessIncidentRemediation => "serverless_incident_remediation",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliDefaultsConfig {
    pub default_profile: Option<String>,
    pub default_provider: Option<String>,
    pub default_region: Option<String>,
    pub default_theme: Option<String>,
    pub default_aws_profile: Option<String>,
}

impl CliDefaultsConfig {
    fn is_empty(&self) -> bool {
        self.default_profile.is_none()
            && self.default_provider.is_none()
            && self.default_region.is_none()
            && self.default_theme.is_none()
            && self.default_aws_profile.is_none()
    }

    fn merge_from(&mut self, overlay: Self) {
        if overlay.default_profile.is_some() {
            self.default_profile = overlay.default_profile;
        }
        if overlay.default_provider.is_some() {
            self.default_provider = overlay.default_provider;
        }
        if overlay.default_region.is_some() {
            self.default_region = overlay.default_region;
        }
        if overlay.default_theme.is_some() {
            self.default_theme = overlay.default_theme;
        }
        if overlay.default_aws_profile.is_some() {
            self.default_aws_profile = overlay.default_aws_profile;
        }
    }
}

fn strip_quotes(raw: &str) -> Result<String, CliFailure> {
    let t = raw.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        let inner = &t[1..t.len() - 1];
        if inner.chars().any(|c| c.is_control()) {
            return Err(CliFailure::runtime(
                "CLI config value contains control characters",
            ));
        }
        Ok(inner.trim().to_string())
    } else {
        if t.chars().any(|c| c.is_control()) {
            return Err(CliFailure::runtime(
                "CLI config value contains control characters",
            ));
        }
        Ok(t.to_string())
    }
}

pub(crate) fn parse_cli_config_str(
    raw: &str,
    label: &str,
) -> Result<CliDefaultsConfig, CliFailure> {
    if raw.len() > MAX_CLI_CONFIG_BYTES {
        return Err(CliFailure::runtime(format!(
            "{label} exceeds {MAX_CLI_CONFIG_BYTES} byte limit"
        )));
    }
    let mut cfg = CliDefaultsConfig::default();
    let mut seen = BTreeSet::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "[defaults]" {
            continue;
        }
        let (key_raw, val_raw) = trimmed
            .split_once('=')
            .or_else(|| trimmed.split_once(':'))
            .ok_or_else(|| {
                CliFailure::runtime(format!(
                    "{label} line {}: expected key: value or key = \"value\"",
                    idx + 1
                ))
            })?;
        let key = key_raw.trim();
        if !seen.insert(key.to_string()) {
            return Err(CliFailure::runtime(format!(
                "{label}: duplicate key '{key}'"
            )));
        }
        let val = strip_quotes(val_raw)?;
        let opt = (!val.is_empty() && val != "null" && val != "~").then_some(val);
        match key {
            "default_profile" => cfg.default_profile = opt,
            "default_provider" => cfg.default_provider = opt,
            "default_region" => cfg.default_region = opt,
            "default_theme" => cfg.default_theme = opt,
            "default_aws_profile" => cfg.default_aws_profile = opt,
            other => {
                return Err(CliFailure::runtime(format!(
                    "{label}: unsupported key '{other}'"
                )));
            }
        }
    }
    Ok(cfg)
}

fn render_cli_config_yaml(cfg: &CliDefaultsConfig) -> String {
    let mut out = String::new();
    for (k, v) in [
        ("default_profile", &cfg.default_profile),
        ("default_provider", &cfg.default_provider),
        ("default_region", &cfg.default_region),
        ("default_theme", &cfg.default_theme),
        ("default_aws_profile", &cfg.default_aws_profile),
    ] {
        if let Some(val) = v {
            let escaped = val.replace('\\', "\\\\").replace('"', "\\\"");
            out.push_str(&format!("{k}: \"{escaped}\"\n"));
        }
    }
    out
}

pub fn load_effective_cli_defaults(
    runtime: &dyn CliReadAccess,
) -> Result<CliDefaultsConfig, CliFailure> {
    let mut merged = CliDefaultsConfig::default();
    if let Some((path, raw)) = runtime.read_first_user_config_bounded(MAX_CLI_CONFIG_BYTES)? {
        let user_cfg = parse_cli_config_str(&raw, &path.display().to_string())?;
        merged.merge_from(user_cfg);
    }
    if let Some(ws_raw) = runtime.read_workspace_rel_bounded(
        CLI_CONFIG_REL_PATH,
        MAX_CLI_CONFIG_BYTES,
        "workspace CLI config",
    )? {
        let ws_cfg = parse_cli_config_str(&ws_raw, CLI_CONFIG_REL_PATH)?;
        merged.merge_from(ws_cfg);
    }
    Ok(merged)
}

#[derive(Debug, Args)]
pub struct SetDefaultModelArgs {
    /// Saved model profile ID to set as workspace default in `.prompt2aws/cli-config.yaml`.
    #[arg(
        value_name = "PROFILE_ID",
        required_unless_present = "clear",
        conflicts_with = "clear"
    )]
    pub profile_id: Option<String>,
    /// Clear `default_profile` from `.prompt2aws/cli-config.yaml`.
    #[arg(long, conflicts_with = "profile_id")]
    pub clear: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

pub fn run_models_set_default(
    args: SetDefaultModelArgs,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_read_only_runtime(global)?;
    let mut cfg = ro
        .read_workspace_rel_bounded(
            CLI_CONFIG_REL_PATH,
            MAX_CLI_CONFIG_BYTES,
            "workspace CLI config",
        )?
        .map(|raw| parse_cli_config_str(&raw, CLI_CONFIG_REL_PATH))
        .transpose()?
        .unwrap_or_default();

    if args.clear {
        let writer = composition::build_output_writer(global)?;
        cfg.default_profile = None;
        if cfg.is_empty() {
            let _ = writer.remove_workspace_cli_config(CLI_CONFIG_REL_PATH)?;
        } else {
            let yaml = render_cli_config_yaml(&cfg);
            writer.write_workspace_cli_config(CLI_CONFIG_REL_PATH, yaml.as_bytes())?;
        }
        if args.json {
            let pretty = serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "action": "clear_default_profile",
                "default_profile": serde_json::Value::Null,
            }))
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{pretty}");
        } else {
            println!("Cleared default model profile from {CLI_CONFIG_REL_PATH}.");
        }
        return Ok(());
    }

    let pid = args
        .profile_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CliFailure::usage("profile ID must not be empty"))?;
    let found_in_ws = match ro.db_state() {
        CliDbState::Ready { .. } | CliDbState::InMemory => ro
            .workspace_read_services()
            .get_model_profile(pid)
            .map_err(|err| CliFailure::from_application_error(&err))?
            .is_some(),
        CliDbState::NotInitialized => false,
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
    };
    let found_global = if found_in_ws {
        false
    } else {
        find_global_profile(pid)?.is_some()
    };
    if !found_in_ws && !found_global {
        let msg = if matches!(ro.db_state(), CliDbState::NotInitialized) {
            format!(
                "model profile '{pid}' not found (not in global profiles and workspace database not initialized)"
            )
        } else {
            format!("model profile '{pid}' not found")
        };
        return Err(CliFailure::runtime(msg)
            .with_error_code("MODEL_NOT_FOUND")
            .with_next_command("prompt2aws models list"));
    }

    cfg.default_profile = Some(pid.to_string());
    let yaml = render_cli_config_yaml(&cfg);
    let writer = composition::build_output_writer(global)?;
    let written = writer.write_workspace_cli_config(CLI_CONFIG_REL_PATH, yaml.as_bytes())?;
    if args.json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "action": "set_default_profile",
            "default_profile": pid,
            "config_path": written,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Set default model profile to '{pid}' in '{}'.",
            written.display()
        );
    }
    Ok(())
}

//! Cross-workspace Global Model Profiles (`~/.prompt2aws/profiles.json`) (`P2-2`).
//!
//! Stores strictly non-secret `SessionModelProfile` metadata; workspace SQLite profiles override
//! global profiles with the same ID. All file writes route through `CliRuntime` / `composition`.

use std::collections::BTreeMap;

use p2a_application::ProbeModelRequest;
use p2a_ports::{ModelStorageMode, ReasoningEffort, SessionModelProfile};
use serde_json::Value;

use crate::commands::models::AddModelArgs;
use crate::commands::output::confirm_or_require_yes;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliRuntime, CliRuntimeOptions};
use crate::composition_profiles::{ensure_global_profiles_path, read_global_profiles_json};

#[derive(Debug, Clone)]
pub struct ScopedProfileEntry {
    pub scope: &'static str,
    pub profile: SessionModelProfile,
}

fn current_cwd() -> Result<std::path::PathBuf, CliFailure> {
    std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))
}

pub fn load_global_profiles() -> Result<Vec<SessionModelProfile>, CliFailure> {
    let cwd = current_cwd()?;
    let Some((_, raw)) = read_global_profiles_json(&cwd)? else {
        return Ok(Vec::new());
    };
    let val: Value = serde_json::from_str(&raw)
        .map_err(|err| CliFailure::runtime(format!("invalid global profiles.json: {err}")))?;
    let arr = val
        .get("profiles")
        .cloned()
        .ok_or_else(|| CliFailure::runtime("global profiles.json missing 'profiles' array"))?;
    let mut profiles: Vec<SessionModelProfile> = serde_json::from_value(arr)
        .map_err(|err| CliFailure::runtime(format!("invalid global profile entry: {err}")))?;
    for p in &mut profiles {
        p.has_api_key = false;
        p.storage_mode = ModelStorageMode::Memory;
    }
    Ok(profiles)
}

pub fn find_global_profile(profile_id: &str) -> Result<Option<SessionModelProfile>, CliFailure> {
    let trimmed = profile_id.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(load_global_profiles()?
        .into_iter()
        .find(|p| p.id == trimmed))
}

pub fn resolve_model_probe_request(
    ro: &CliRuntime,
    profile_id: &str,
) -> Result<ProbeModelRequest, CliFailure> {
    let trimmed = profile_id.trim();
    let ws_profile = match ro.db_state() {
        CliDbState::Ready { .. } | CliDbState::InMemory => ro
            .services
            .models
            .get_profile(trimmed)
            .map_err(|err| CliFailure::from_application_error(&err))?,
        CliDbState::NotInitialized => None,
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
    if let Some(profile) = ws_profile {
        return Ok(ProbeModelRequest {
            profile_id: Some(trimmed.to_string()),
            protocol_or_provider: profile.protocol,
            ..Default::default()
        });
    }
    if let Some(gp) = find_global_profile(trimmed)? {
        return Ok(ProbeModelRequest {
            profile_id: None,
            protocol_or_provider: gp.protocol,
            model_id: Some(gp.model_id),
            base_url: gp.base_url,
            use_session_byok_fallback: true,
            ..Default::default()
        });
    }
    let msg = if matches!(ro.db_state(), CliDbState::NotInitialized) {
        format!("model profile '{trimmed}' not found (not in global profiles and workspace database not initialized)")
    } else {
        format!("model profile '{trimmed}' not found")
    };
    Err(CliFailure::runtime(msg)
        .with_error_code("MODEL_NOT_FOUND")
        .with_next_command("prompt2aws models list"))
}

fn serialize_global_profiles(profiles: &[SessionModelProfile]) -> Result<Vec<u8>, CliFailure> {
    let payload = serde_json::json!({
        "schema_version": 1,
        "profiles": profiles,
    });
    let mut bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|err| CliFailure::runtime(format!("failed serializing global profiles: {err}")))?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Merges workspace SQLite profiles with read-only global profiles (workspace wins on ID match).
pub fn merge_workspace_and_global_profiles(
    workspace_profiles: Vec<SessionModelProfile>,
    global_profiles: Vec<SessionModelProfile>,
) -> Vec<ScopedProfileEntry> {
    let mut by_id: BTreeMap<String, ScopedProfileEntry> = BTreeMap::new();
    for p in global_profiles {
        by_id.insert(
            p.id.clone(),
            ScopedProfileEntry {
                scope: "global",
                profile: p,
            },
        );
    }
    for p in workspace_profiles {
        by_id.insert(
            p.id.clone(),
            ScopedProfileEntry {
                scope: "workspace",
                profile: p,
            },
        );
    }
    by_id.into_values().collect()
}

pub fn save_global_model_profile(
    args: &AddModelArgs,
    global: &GlobalCliArgs,
) -> Result<SessionModelProfile, CliFailure> {
    if args.with_api_key {
        return Err(CliFailure::usage(
            "global profiles store metadata only; use `prompt2aws auth set <provider>` for credentials",
        ));
    }
    let id = args
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CliFailure::usage("--id is required when adding a global model profile"))?
        .to_string();
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let mut profiles = load_global_profiles()?;
    let reasoning = args
        .reasoning_effort
        .and_then(|e| ReasoningEffort::parse(e.as_str()));
    let entry = SessionModelProfile {
        id,
        provider_preset: args.preset.clone(),
        protocol: args.protocol.as_str().to_string(),
        model_id: args.model.clone(),
        base_url: args.base_url.clone(),
        has_api_key: false,
        storage_mode: ModelStorageMode::Memory,
        reasoning_effort: reasoning,
        max_output_tokens: args.max_output_tokens,
    };
    profiles.retain(|p| p.id != entry.id);
    profiles.push(entry.clone());
    profiles.sort_by(|a, b| a.id.cmp(&b.id));
    let target = ensure_global_profiles_path()?;
    let bytes = serialize_global_profiles(&profiles)?;
    runtime.write_file_atomic(&target, &bytes)?;
    Ok(entry)
}

pub fn delete_global_model_profile(
    profile_id: &str,
    yes: bool,
    global: &GlobalCliArgs,
) -> Result<usize, CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let mut profiles = load_global_profiles()?;
    let before = profiles.len();
    profiles.retain(|p| p.id != profile_id);
    if profiles.len() == before {
        return Err(CliFailure::runtime(format!(
            "global model profile '{profile_id}' not found"
        )));
    }
    confirm_or_require_yes(
        yes,
        &format!("Delete global model profile '{profile_id}' from ~/.prompt2aws/profiles.json?"),
    )?;
    let target = ensure_global_profiles_path()?;
    let bytes = serialize_global_profiles(&profiles)?;
    runtime.write_file_atomic(&target, &bytes)?;
    Ok(profiles.len())
}

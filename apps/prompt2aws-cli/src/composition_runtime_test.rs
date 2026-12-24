//! Compile-time and structural isolation contract tests for S1-5 CLI runtime types.
//!
//! Verifies that `ComputeCliRuntime` and `ReadOnlyCliRuntime` carry zero write backing,
//! zero mutating methods, and leave uninitialized workspaces untouched on disk, while
//! `composition.rs` remains the sole module referencing `p2a_infrastructure`.

use std::any::TypeId;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use p2a_infrastructure::CURRENT_DB_MIGRATION_VERSION;

use super::{
    build_auth_read_runtime, build_compute_runtime, build_output_writer, build_read_only_runtime,
    build_writable_runtime, CliDbState, CliOutputWriter, CliReadAccess, CliWorkspaceReadAccess,
    ComputeCliRuntime, ReadOnlyCliRuntime, WritableCliRuntime,
};
use crate::cli_types::GlobalCliArgs;

static NEXT_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempWorkspaceGuard {
    dir: PathBuf,
}

impl TempWorkspaceGuard {
    fn create(label: &str) -> Result<Self, String> {
        let seq = NEXT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("p2a_s15_{label}_{}_{seq}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| format!("cleanup {}: {e}", dir.display()))?;
        }
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        Ok(Self { dir })
    }

    fn global(&self) -> GlobalCliArgs {
        GlobalCliArgs {
            workspace: Some(self.dir.clone()),
            ..GlobalCliArgs::default()
        }
    }
}

impl Drop for TempWorkspaceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn assert_cli_read_access<T: CliReadAccess>(_: &T) {}

fn assert_cli_workspace_read_access<T: CliWorkspaceReadAccess>(_: &T) {}

fn extract_braced_block<'a>(src: &'a str, marker: &str) -> Result<&'a str, String> {
    let start = src
        .find(marker)
        .ok_or_else(|| format!("missing marker '{marker}'"))?;
    let tail = &src[start..];
    let open = tail
        .find('{')
        .ok_or_else(|| format!("missing '{{' after '{marker}'"))?;
    let mut depth = 0usize;
    for (idx, ch) in tail[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(&tail[open..=open + idx]);
                }
            }
            _ => {}
        }
    }
    Err(format!("unclosed block for '{marker}'"))
}

#[test]
fn s1_5_runtime_types_are_compile_time_distinct_and_satisfy_read_traits() -> Result<(), String> {
    assert_ne!(
        TypeId::of::<ComputeCliRuntime>(),
        TypeId::of::<ReadOnlyCliRuntime>()
    );
    assert_ne!(
        TypeId::of::<ReadOnlyCliRuntime>(),
        TypeId::of::<WritableCliRuntime>()
    );
    assert_ne!(
        TypeId::of::<ComputeCliRuntime>(),
        TypeId::of::<WritableCliRuntime>()
    );
    assert_ne!(
        TypeId::of::<CliOutputWriter>(),
        TypeId::of::<ComputeCliRuntime>()
    );
    assert_ne!(
        TypeId::of::<CliOutputWriter>(),
        TypeId::of::<ReadOnlyCliRuntime>()
    );

    let ws = TempWorkspaceGuard::create("distinct")?;
    let global = ws.global();

    let compute = build_compute_runtime(&global).map_err(|e| e.message)?;
    assert_cli_read_access(&compute);
    let _ = compute.read_services().catalog_asset_mode_str();
    assert!(
        !ws.dir.join(".prompt2aws").exists(),
        "ComputeCliRuntime must not create .prompt2aws directory"
    );

    let ro = build_read_only_runtime(&global).map_err(|e| e.message)?;
    assert_cli_read_access(&ro);
    assert_cli_workspace_read_access(&ro);
    assert_eq!(ro.db_state(), &CliDbState::NotInitialized);
    assert!(!ro.is_db_ready());
    assert!(
        !ws.dir.join(".prompt2aws").exists(),
        "ReadOnlyCliRuntime must not create .prompt2aws directory"
    );

    let auth_ro = build_auth_read_runtime(&global).map_err(|e| e.message)?;
    assert_cli_workspace_read_access(&auth_ro);
    assert_eq!(auth_ro.db_state(), &CliDbState::InMemory);
    assert!(!auth_ro.is_db_ready());
    let _ = auth_ro.workspace_read_services().auth_status();
    assert!(!ws.dir.join(".prompt2aws").exists());

    let writer = build_output_writer(&global).map_err(|e| e.message)?;
    let out_file = ws.dir.join("out.txt");
    writer
        .write_file_atomic(&out_file, b"ok")
        .map_err(|e| e.message)?;
    assert_eq!(fs::read(&out_file).map_err(|e| e.to_string())?, b"ok");
    assert!(
        !ws.dir
            .join(".prompt2aws")
            .join("prompt2aws.sqlite")
            .exists(),
        "CliOutputWriter must not create SQLite database"
    );

    let writable = build_writable_runtime(&global).map_err(|e| e.message)?;
    assert_cli_workspace_read_access(&writable);
    assert_eq!(
        writable.db_state(),
        &CliDbState::Ready {
            version: CURRENT_DB_MIGRATION_VERSION
        }
    );
    let _ = writable.services();
    Ok(())
}

#[test]
fn s1_5_compute_and_readonly_runtimes_expose_zero_write_backing_or_write_methods(
) -> Result<(), String> {
    let comp_src = include_str!("composition.rs");
    let access_src = include_str!("composition_access.rs");
    let opts_src = include_str!("composition_opts.rs");

    assert!(
        !comp_src.contains("enum RuntimeBacking") && !comp_src.contains("RuntimeBacking::"),
        "RuntimeBacking runtime-mode enum must stay eliminated"
    );
    assert!(
        !comp_src.contains("struct CliRuntime ")
            && !comp_src.contains("struct CliRuntime\n")
            && !comp_src.contains("fn build_cli_runtime("),
        "legacy unified CliRuntime / build_cli_runtime must stay eliminated"
    );
    assert!(
        !opts_src.contains("pub struct CliRuntimeOptions")
            && !opts_src.contains("enum CliRuntimeMode"),
        "CliRuntimeOptions must remain pub(crate) without CliRuntimeMode"
    );

    let compute_struct = extract_braced_block(comp_src, "pub struct ComputeCliRuntime")?;
    let ro_struct = extract_braced_block(comp_src, "pub struct ReadOnlyCliRuntime")?;
    for (name, block) in [
        ("ComputeCliRuntime", compute_struct),
        ("ReadOnlyCliRuntime", ro_struct),
    ] {
        assert!(
            block.contains("ReadExistingContainer"),
            "{name} must wrap ReadExistingContainer"
        );
        assert!(
            !block.contains("AppContainer")
                && !block.contains("WorkspaceProjectStore")
                && !block.contains("CliOutputWriter")
                && !block.contains("pub services"),
            "{name} must not hold write backing or public AppServices"
        );
    }

    assert!(
        !comp_src.contains("impl ComputeCliRuntime")
            && !comp_src.contains("impl ReadOnlyCliRuntime"),
        "ComputeCliRuntime and ReadOnlyCliRuntime must have zero inherent write impl blocks"
    );
    let comp_lines = comp_src.lines().count();
    assert!(
        comp_lines <= 200,
        "composition.rs must remain <= 200 LOC of pure DI wiring (found {comp_lines} LOC)"
    );

    let forbidden_write_tokens = [
        "fn write_",
        "fn remove_",
        "fn prepare_output_",
        "fn acquire_write_lease",
        "fn run_multicall_",
        "fn services(",
        "WorkspaceWriteLease",
        "save_profile",
        "delete_profile",
        "auth_set_secret",
        "auth_delete_secret",
        "import_or_replace_document",
        "restore_version",
        "apply_topology_patch",
        "apply_layout_command",
        "auto_layout_atomic",
        "decide_proposal_cas",
        "sync_official_icons",
        "undo_document",
        "redo_document",
        "delete_document",
        "record_audit_event",
    ];
    for (src_label, src) in [
        ("composition_access.rs", access_src),
        (
            "composition_read_services/mod.rs",
            include_str!("composition_read_services/mod.rs"),
        ),
        (
            "composition_read_services/governance_iac.rs",
            include_str!("composition_read_services/governance_iac.rs"),
        ),
        (
            "composition_read_services/render_catalog.rs",
            include_str!("composition_read_services/render_catalog.rs"),
        ),
        (
            "composition_read_services/cloud_ai.rs",
            include_str!("composition_read_services/cloud_ai.rs"),
        ),
    ] {
        for tok in forbidden_write_tokens {
            assert!(
                !src.contains(tok),
                "{src_label} read traits/facades must not expose mutating surface '{tok}'"
            );
        }
    }
    Ok(())
}

#[test]
fn s1_5_gate2_infrastructure_imports_confined_to_composition_rs() {
    let peer_modules = [
        (
            "composition_access.rs",
            include_str!("composition_access.rs"),
        ),
        (
            "composition_read_services/mod.rs",
            include_str!("composition_read_services/mod.rs"),
        ),
        (
            "composition_read_services/governance_iac.rs",
            include_str!("composition_read_services/governance_iac.rs"),
        ),
        (
            "composition_read_services/render_catalog.rs",
            include_str!("composition_read_services/render_catalog.rs"),
        ),
        (
            "composition_read_services/cloud_ai.rs",
            include_str!("composition_read_services/cloud_ai.rs"),
        ),
        ("composition_opts.rs", include_str!("composition_opts.rs")),
        (
            "composition_writer.rs",
            include_str!("composition_writer.rs"),
        ),
        ("composition_ws_fs.rs", include_str!("composition_ws_fs.rs")),
        (
            "composition_builders.rs",
            include_str!("composition_builders.rs"),
        ),
        ("main.rs", include_str!("main.rs")),
        (
            "commands/config/auth.rs",
            include_str!("commands/config/auth.rs"),
        ),
        (
            "commands/config/auth_probe.rs",
            include_str!("commands/config/auth_probe.rs"),
        ),
    ];
    for (name, src) in peer_modules {
        let has_code_ref = src
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .any(|line| line.contains("p2a_infrastructure"));
        assert!(
            !has_code_ref && !src.contains("p2a_infrastructure::"),
            "Gate 2 violation: {name} must not import or use p2a_infrastructure"
        );
    }
}

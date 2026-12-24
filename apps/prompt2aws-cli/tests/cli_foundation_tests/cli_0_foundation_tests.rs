//! `CLI-0` foundation tests: global flag placement, workspace/DB precedence, bounded readers,
//! symlink/reparse checks, overwrite & ExternalWrite guards, typed exit codes, and secret hygiene.

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig, ReadExistingDbState};
use p2a_schema::parse_yaml;
use serde_json::Value;

fn fixture_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(rel)
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_cli0_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    assert!(fs::create_dir_all(&dir).is_ok());
    dir
}

#[test]
fn cli0_global_flags_work_before_and_after_subcommands_and_respect_precedence() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    assert!(golden.exists());

    let dir = temp_test_dir("global_flags");
    let ws_cli = dir.join("ws_cli");
    let ws_env = dir.join("ws_env");
    let cwd_dir = dir.join("cwd_dir");
    assert!(fs::create_dir_all(&cwd_dir).is_ok());

    // 1. `--quiet` / `-q` and `--workspace` accepted before AND after subcommand.
    for args in [
        vec!["--quiet", "validate"],
        vec!["validate", "--quiet"],
        vec!["-q", "validate"],
    ] {
        let out = Command::new(bin)
            .args(&args)
            .arg(&golden)
            .arg("--workspace")
            .arg(dir.join("nonexistent_compute_ws"))
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(
            out.status.success(),
            "args={args:?} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // ComputeOnly `validate` MUST NOT create nonexistent `--workspace` directory!
    assert!(!dir.join("nonexistent_compute_ws").exists());

    // 2. `--catalog` works before and after `icons info` without clap duplicate ID errors.
    let bad_cat = dir.join("missing_catalog");
    for args in [
        vec!["--catalog", &bad_cat.to_string_lossy(), "icons", "info"],
        vec!["icons", "info", "--catalog", &bad_cat.to_string_lossy()],
    ] {
        let out = Command::new(bin)
            .args(&args)
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("explicit catalog directory"));
    }

    // 3. Precedence: `--workspace` beats `P2A_WORKSPACE_DIR`, and recomputes `db_path` inside `ws_cli`!
    let target_doc = ws_cli.join("doc.p2a.yaml");
    assert!(fs::create_dir_all(&ws_cli).is_ok());
    assert!(fs::copy(&golden, &target_doc).is_ok());

    let edit_out = Command::new(bin)
        .current_dir(&cwd_dir)
        .args(["--workspace"])
        .arg(&ws_cli)
        .arg("edit")
        .arg(&target_doc)
        .arg("Add worker Lambda")
        .args(["--provider", "mock", "--yes", "--json-report"])
        .env("P2A_WORKSPACE_DIR", &ws_env)
        .env_remove("P2A_DB_PATH")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        edit_out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&edit_out.stderr)
    );
    // DB must be created in `ws_cli/.prompt2aws/prompt2aws.sqlite`, NOT `ws_env` or `cwd_dir`!
    assert!(ws_cli
        .join(".prompt2aws")
        .join("prompt2aws.sqlite")
        .is_file());
    assert!(!ws_env.exists());
    assert!(!cwd_dir.join(".prompt2aws").exists());

    // 4. Audit log and JSON stdout MUST NOT contain `token_nonce` or `nonce`.
    let stdout_str = String::from_utf8_lossy(&edit_out.stdout);
    assert!(!stdout_str.contains("token_nonce"));
    assert!(!stdout_str.contains("\"nonce\""));

    let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: ws_cli.clone(),
        db_path: ws_cli.join(".prompt2aws").join("prompt2aws.sqlite"),
        ..Default::default()
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());
    let events = container
        .services
        .workspace_policy()
        .list_audit_events(None, 10)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!events.is_empty());
    for evt in &events {
        assert!(evt.details_redacted.get("token_nonce").is_none());
    }

    drop(container);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli0_bounded_readers_stdin_iac_limits_and_symlink_guards() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_bytes = fs::read(&golden).ok().unwrap_or_else(|| unreachable!());
    let dir = temp_test_dir("bounded_readers");

    // 1. Bounded stdin `-` works for `validate -` and `format -`.
    let mut child = Command::new(bin)
        .args(["validate", "-", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut stdin) = child.stdin.take() {
        assert!(stdin.write_all(&golden_bytes).is_ok());
    }
    let res = child
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        res.status.success(),
        "validate - failed: {}",
        String::from_utf8_lossy(&res.stderr)
    );
    let val_json: Value = serde_json::from_slice(&res.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(val_json["ok"], true);

    // 2. Oversized (> 4 MiB) stdin `-` rejected with exit code 2.
    let mut big_child = Command::new(bin)
        .args(["validate", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut stdin) = big_child.stdin.take() {
        let payload = vec![b'a'; 4 * 1024 * 1024 + 64];
        let _ = stdin.write_all(&payload);
    }
    let big_res = big_child
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(big_res.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&big_res.stderr).contains("limit"));

    // 3. `--doc` selector returns clean exit 2 until CLI-2 wiring.
    let doc_res = Command::new(bin)
        .args(["validate", "--doc", "sample-1"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(doc_res.status.code(), Some(2));

    // 4. IaC bounded reader rejects single `.tf` > 512 KiB and > 6 directory depth.
    let huge_tf = dir.join("huge.tf");
    assert!(fs::write(&huge_tf, "a".repeat(512 * 1024 + 10)).is_ok());
    let huge_tf_res = Command::new(bin)
        .args(["iac", "validate"])
        .arg(&huge_tf)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(huge_tf_res.status.code(), Some(2));

    let deep_root = dir.join("deep");
    let mut deep_cur = deep_root.clone();
    for i in 1..=7 {
        deep_cur = deep_cur.join(format!("d{i}"));
    }
    assert!(fs::create_dir_all(&deep_cur).is_ok());
    assert!(fs::write(
        deep_cur.join("main.tf"),
        "resource \"aws_s3_bucket\" \"b\" {}"
    )
    .is_ok());
    let deep_res = Command::new(bin)
        .args(["iac", "validate"])
        .arg(&deep_root)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(deep_res.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&deep_res.stderr).contains("depth"));

    // 5. Symlink file rejected by document reader (when OS allows creating symlinks).
    let sym_target = dir.join("sym_doc.p2a.yaml");
    #[cfg(unix)]
    let sym_res = std::os::unix::fs::symlink(&golden, &sym_target);
    #[cfg(windows)]
    let sym_res = std::os::windows::fs::symlink_file(&golden, &sym_target);
    if sym_res.is_ok() {
        let out = Command::new(bin)
            .args(["validate"])
            .arg(&sym_target)
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(out.status.code(), Some(2));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli0_overwrite_and_external_write_guards_exit_4_and_preserve_targets() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let dir = temp_test_dir("guards");
    let ws = dir.join("ws");
    let outside = dir.join("outside");
    assert!(fs::create_dir_all(&ws).is_ok());

    let cfn = ws.join("stack.yaml");
    assert!(fs::write(
        &cfn,
        "AWSTemplateFormatVersion: '2010-09-09'\nResources:\n  DataBucket:\n    Type: AWS::S3::Bucket\n"
    )
    .is_ok());

    let existing = ws.join("existing.p2a.yaml");
    let sentinel = "SENTINEL_DO_NOT_OVERWRITE\n";
    assert!(fs::write(&existing, sentinel).is_ok());

    // 1. `iac import --out <existing>` without `--yes` exits 4 and preserves `existing`.
    let imp_no_yes = Command::new(bin)
        .current_dir(&ws)
        .args(["--workspace"])
        .arg(&ws)
        .args(["iac", "import"])
        .arg(&cfn)
        .args(["--kind", "cloudformation", "--out"])
        .arg(&existing)
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(imp_no_yes.status.code(), Some(4));
    assert_eq!(
        fs::read_to_string(&existing).ok().as_deref(),
        Some(sentinel)
    );

    // 2. `iac import --out <existing> --yes` succeeds and overwrites.
    let imp_yes = Command::new(bin)
        .current_dir(&ws)
        .args(["--workspace"])
        .arg(&ws)
        .args(["iac", "import"])
        .arg(&cfn)
        .args(["--kind", "cloudformation", "--out"])
        .arg(&existing)
        .arg("--yes")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(imp_yes.status.success());
    assert_ne!(
        fs::read_to_string(&existing).ok().as_deref(),
        Some(sentinel)
    );

    // 3. `render --out <outside_dir_not_created/out.svg>` without `--yes` exits 4 and does NOT create parent dir!
    let outside_nested = outside.join("should_not_create").join("out.svg");
    let ren_ext = Command::new(bin)
        .current_dir(&ws)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render"])
        .arg(&golden)
        .args(["--format", "svg", "--out"])
        .arg(&outside_nested)
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ren_ext.status.code(), Some(4));
    assert!(!outside.exists());

    // 4. `render --out <existing_svg>` without `--yes` exits 4 and keeps existing bytes intact.
    let existing_svg = ws.join("keep.svg");
    assert!(fs::write(&existing_svg, "<svg>KEEP</svg>").is_ok());
    let ren_ow = Command::new(bin)
        .current_dir(&ws)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render"])
        .arg(&golden)
        .args(["--format", "svg", "--out"])
        .arg(&existing_svg)
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ren_ow.status.code(), Some(4));
    assert_eq!(
        fs::read_to_string(&existing_svg).ok().as_deref(),
        Some("<svg>KEEP</svg>")
    );

    // 5. `discover --out <new_file>` without `--yes` exits 4 and creates nothing.
    let disc_out = ws.join("disc.p2a.yaml");
    let disc_res = Command::new(bin)
        .current_dir(&ws)
        .args(["--workspace"])
        .arg(&ws)
        .args(["discover", "--target", "mock", "--out"])
        .arg(&disc_out)
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(disc_res.status.code(), Some(4));
    assert!(!disc_out.exists());

    // 6. `terraform --out <dir>` without `--yes` exits 4 and creates no directory.
    let tf_dir = ws.join("tf_unapproved");
    let tf_res = Command::new(bin)
        .current_dir(&ws)
        .args(["--workspace"])
        .arg(&ws)
        .args(["terraform"])
        .arg(&golden)
        .args(["--out"])
        .arg(&tf_dir)
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_res.status.code(), Some(4));
    assert!(!tf_dir.exists());

    // 7. Relative `--out` resolves against `cwd`, NOT `workspace_dir`.
    let other_cwd = dir.join("other_cwd");
    assert!(fs::create_dir_all(&other_cwd).is_ok());
    let rel_render = Command::new(bin)
        .current_dir(&other_cwd)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render"])
        .arg(&golden)
        .args(["--format", "svg", "--out", "rel_out.svg", "--yes"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        rel_render.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&rel_render.stderr)
    );
    assert!(other_cwd.join("rel_out.svg").is_file());
    assert!(!ws.join("rel_out.svg").exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli0_typed_exit_codes_0_1_2_3_4() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let dir = temp_test_dir("exit_codes");

    // Exit 1: invalid YAML schema
    let bad_yaml = dir.join("bad.p2a.yaml");
    assert!(fs::write(&bad_yaml, "not_valid: [unclosed").is_ok());
    let code1 = Command::new(bin)
        .args(["validate"])
        .arg(&bad_yaml)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(code1.status.code(), Some(1));

    // Exit 2: missing input file
    let code2 = Command::new(bin)
        .args(["validate"])
        .arg(dir.join("does_not_exist.p2a.yaml"))
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(code2.status.code(), Some(2));

    // Exit 3: Edit Gate conflict
    let edit_target = dir.join("conflict.p2a.yaml");
    let orig = fs::read_to_string(&golden)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fs::write(&edit_target, &orig).is_ok());
    let mut child = Command::new(bin)
        .args(["--workspace"])
        .arg(&dir)
        .arg("edit")
        .arg(&edit_target)
        .arg("Add worker Lambda")
        .args(["--provider", "mock"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut stderr_pipe = child.stderr.take().unwrap_or_else(|| unreachable!());
    let mut captured = String::new();
    let mut buf = [0u8; 256];
    while !captured.contains("Apply this AI proposal?") {
        let n = stderr_pipe.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        captured.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(fs::write(&edit_target, orig.replace("CloudFront", "CHANGED_ON_DISK")).is_ok());
    if let Some(mut stdin_pipe) = child.stdin.take() {
        let _ = writeln!(stdin_pipe, "y");
        let _ = stdin_pipe.flush();
    }
    let status3 = child.wait().ok().unwrap_or_else(|| unreachable!());
    assert_eq!(status3.code(), Some(3));

    // Exit 4: user declines edit confirmation (`n`)
    let decline_target = dir.join("decline.p2a.yaml");
    assert!(fs::copy(&golden, &decline_target).is_ok());
    let mut child4 = Command::new(bin)
        .args(["--workspace"])
        .arg(&dir)
        .arg("edit")
        .arg(&decline_target)
        .arg("Add worker Lambda")
        .args(["--provider", "mock"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut stdin_pipe) = child4.stdin.take() {
        let _ = writeln!(stdin_pipe, "n");
        let _ = stdin_pipe.flush();
    }
    let out4 = child4
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(out4.status.code(), Some(4));

    let _ = Path::new(&dir);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli0_read_existing_zero_write_and_live_wal_visibility() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let dir = temp_test_dir("read_existing");

    // 1. CLI `generate --dry-run` on nonexistent workspace creates ZERO files or directories.
    let nonexistent_ws = dir.join("uninit_ws");
    let gen_dry = Command::new(bin)
        .args(["--workspace"])
        .arg(&nonexistent_ws)
        .args([
            "generate",
            "Build a serverless API",
            "--provider",
            "mock",
            "--dry-run",
            "--json-report",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        gen_dry.status.success(),
        "generate --dry-run failed: {}",
        String::from_utf8_lossy(&gen_dry.stderr)
    );
    assert!(!nonexistent_ws.exists());

    // 2. CLI `edit --dry-run` on an existing empty workspace creates ZERO `.prompt2aws` state.
    let empty_ws = dir.join("empty_ws");
    assert!(fs::create_dir_all(&empty_ws).is_ok());
    let edit_dry = Command::new(bin)
        .args(["--workspace"])
        .arg(&empty_ws)
        .args(["edit"])
        .arg(&golden)
        .args([
            "Add worker Lambda",
            "--provider",
            "mock",
            "--dry-run",
            "--json-report",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        edit_dry.status.success(),
        "edit --dry-run failed: {}",
        String::from_utf8_lossy(&edit_dry.stderr)
    );
    assert!(!empty_ws.join(".prompt2aws").exists());

    // 3. `build_read_existing` on uninitialized workspace reports NotInitialized with zero writes.
    let uninit_db = empty_ws.join(".prompt2aws").join("prompt2aws.sqlite");
    let ro_empty =
        AppContainer::build_read_existing(AppContainerConfig::from_p2a_config(P2aConfig {
            workspace_dir: empty_ws.clone(),
            db_path: uninit_db.clone(),
            ..Default::default()
        }))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ro_empty.db_state(), &ReadExistingDbState::NotInitialized);
    assert!(!ro_empty.is_db_ready());
    assert!(!empty_ws.join(".prompt2aws").exists());
    let empty_docs = ro_empty
        .services()
        .document_queries()
        .list_documents()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(empty_docs.is_empty());

    // 4. Live WAL visibility: writer holds open WAL connection and saves doc; read-existing sees it.
    let live_ws = dir.join("live_ws");
    let live_db = live_ws.join(".prompt2aws").join("prompt2aws.sqlite");
    let writer = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: live_ws.clone(),
        db_path: live_db.clone(),
        ..Default::default()
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());
    let mut doc = parse_yaml(
        &fs::read_to_string(&golden)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    doc.meta.id = "wal-visible-doc".to_string();
    assert!(writer
        .services
        .document_commands()
        .save_document(
            None,
            &doc,
            &p2a_ports::ApprovalActor::CliUser,
            "wal seed",
            None,
            1000,
        )
        .is_ok());

    let ro_live =
        AppContainer::build_read_existing(AppContainerConfig::from_p2a_config(P2aConfig {
            workspace_dir: live_ws.clone(),
            db_path: live_db.clone(),
            ..Default::default()
        }))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(matches!(
        ro_live.db_state(),
        ReadExistingDbState::Ready { version: 9 }
    ));
    assert!(ro_live.is_db_ready());
    let listed = ro_live
        .services()
        .document_queries()
        .list_documents()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(listed.iter().any(|d| d.id == "wal-visible-doc"));
    // Attempting a write via ReadExisting fails cleanly.
    assert!(ro_live
        .services()
        .document_commands()
        .save_document(
            None,
            &doc,
            &p2a_ports::ApprovalActor::CliUser,
            "wal read-only fail",
            None,
            1001,
        )
        .is_err());

    drop(ro_live);
    drop(writer);
    let _ = fs::remove_dir_all(&dir);
}

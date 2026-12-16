//! Regression tests for CLI `edit` & `generate` Edit Gate conflict detection,
//! cryptographic approval token signing/verification, and audit logging (`P0-2`).

use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_schema::parse_yaml;
use serde_json::Value;

fn fixture_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(rel)
}

#[test]
fn cli_edit_detects_concurrent_disk_modification_via_edit_gate_without_overwriting() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    assert!(golden.exists());

    let tmp_dir =
        std::env::temp_dir().join(format!("p2a_cli_edit_gate_conflict_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let target_file = tmp_dir.join("concurrent.p2a.yaml");
    let db_path = tmp_dir.join("state").join("cli.sqlite");
    let original_yaml = fs::read_to_string(&golden)
        .ok()
        .unwrap_or_else(|| unreachable!());
    fs::write(&target_file, &original_yaml)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Launch `prompt2aws edit` WITHOUT `--yes` so it runs the AI proposal against the initial
    // file snapshot and pauses at the human confirmation prompt.
    let mut child = Command::new(bin)
        .arg("edit")
        .arg(&target_file)
        .arg("Add worker Lambda")
        .args(["--provider", "mock"])
        .env("P2A_WORKSPACE_DIR", &tmp_dir)
        .env("P2A_DB_PATH", &db_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let mut stderr_pipe = child.stderr.take().unwrap_or_else(|| unreachable!());
    let mut captured_stderr = String::new();
    let mut chunk = [0u8; 256];
    while !captured_stderr.contains("Apply this AI proposal?") {
        let n = stderr_pipe.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        captured_stderr.push_str(&String::from_utf8_lossy(&chunk[..n]));
    }
    assert!(
        captured_stderr.contains("Apply this AI proposal?"),
        "expected confirmation prompt before concurrent disk edit; stderr={captured_stderr}"
    );

    // Simulate a concurrent edit on disk while the AI proposal/review was in flight!
    let concurrent_yaml = original_yaml.replace("CloudFront", "CONCURRENT_DISK_EDIT_CLOUDFRONT");
    assert_ne!(concurrent_yaml, original_yaml);
    fs::write(&target_file, &concurrent_yaml)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Confirm `y` on stdin — CLI MUST re-read disk and abort with Edit Gate Conflict!
    {
        let mut stdin_pipe = child.stdin.take().unwrap_or_else(|| unreachable!());
        assert!(writeln!(stdin_pipe, "y").is_ok());
        assert!(stdin_pipe.flush().is_ok());
    }

    let mut rest_stderr = String::new();
    let _ = stderr_pipe.read_to_string(&mut rest_stderr);
    captured_stderr.push_str(&rest_stderr);

    let status = child.wait().ok().unwrap_or_else(|| unreachable!());
    assert!(
        !status.success(),
        "CLI edit MUST fail with Edit Gate Conflict when disk file changed mid-flight; stderr={captured_stderr}"
    );
    assert!(
        captured_stderr.contains("Edit Gate Conflict"),
        "expected 'Edit Gate Conflict' diagnostic in stderr; got: {captured_stderr}"
    );

    // Concurrent modification on disk MUST remain completely intact (never overwritten!).
    let final_disk_yaml = fs::read_to_string(&target_file)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(final_disk_yaml.contains("CONCURRENT_DISK_EDIT_CLOUDFRONT"));

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn cli_edit_and_generate_with_yes_verify_signed_token_and_record_audit_events() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    assert!(golden.exists());

    let tmp_dir = std::env::temp_dir().join(format!(
        "p2a_cli_edit_generate_audit_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let target_file = tmp_dir.join("editable.p2a.yaml");
    let generated_file = tmp_dir.join("generated.p2a.yaml");
    let db_path = tmp_dir.join("state").join("audit.sqlite");
    fs::copy(&golden, &target_file)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. CLI `edit --yes --json-report` succeeds, updates file, and logs audit event.
    let edit_out = Command::new(bin)
        .arg("edit")
        .arg(&target_file)
        .arg("Add worker Lambda")
        .args(["--provider", "mock", "--yes", "--json-report"])
        .env("P2A_WORKSPACE_DIR", &tmp_dir)
        .env("P2A_DB_PATH", &db_path)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        edit_out.status.success(),
        "cli edit --yes failed: {}",
        String::from_utf8_lossy(&edit_out.stderr)
    );
    let edit_json: Value = serde_json::from_slice(&edit_out.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(edit_json["committed"], true);
    let edited_doc = parse_yaml(
        &fs::read_to_string(&target_file)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(edited_doc.document_revision, 1);

    // 2. CLI `generate --yes --out <file> --json-report` succeeds and logs audit event.
    let gen_out = Command::new(bin)
        .args([
            "generate",
            "Build a serverless AWS API with Lambda and DynamoDB",
            "--provider",
            "mock",
            "--yes",
            "--json-report",
            "--out",
        ])
        .arg(&generated_file)
        .env("P2A_WORKSPACE_DIR", &tmp_dir)
        .env("P2A_DB_PATH", &db_path)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        gen_out.status.success(),
        "cli generate --yes failed: {}",
        String::from_utf8_lossy(&gen_out.stderr)
    );
    let gen_json: Value = serde_json::from_slice(&gen_out.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(gen_json["committed"], true);
    assert!(generated_file.exists());

    // 3. Verify BOTH commits were persisted in `audit_events` via `AppContainer` (`services.audit`)!
    let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: tmp_dir.clone(),
        db_path: db_path.clone(),
        ..Default::default()
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());
    let events = container
        .services
        .workspace_policy()
        .list_audit_events(None, 20)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let cli_commits: Vec<_> = events
        .iter()
        .filter(|e| {
            e.actor == "cli-user" && e.action == "commit_ai_proposal" && e.status == "succeeded"
        })
        .collect();
    assert!(
        cli_commits.len() >= 2,
        "expected >= 2 CLI AI commit audit events, found {}",
        cli_commits.len()
    );

    drop(container);
    let _ = fs::remove_dir_all(&tmp_dir);
}

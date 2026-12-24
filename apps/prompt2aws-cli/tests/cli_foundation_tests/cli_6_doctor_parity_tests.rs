//! `CLI-6` integration tests for `doctor` (pure `ReadExisting`, zero writes/subprocesses,
//! `found-not-executed` PATH scan), `icons search --json` / `icons info --human`, and full
//! `--doc ID` parity across all read commands.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn temp_ws(tag: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_cli6_{tag}_{nanos}"));
    let _ = fs::create_dir_all(&dir);
    dir
}

#[test]
fn cli6_doctor_readonly_path_scan_and_icons_outputs() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("doctor");
    let fake_bin_dir = ws.join("fake_path_bin");
    assert!(fs::create_dir_all(&fake_bin_dir).is_ok());

    #[cfg(windows)]
    let tf_name = "terraform.exe";
    #[cfg(not(windows))]
    let tf_name = "terraform";
    // Sentinel file that would fail if executed; `doctor` must NEVER execute it.
    assert!(fs::write(fake_bin_dir.join(tf_name), b"not-a-real-binary").is_ok());

    // 1. `doctor --json` on uninitialized workspace creates ZERO `.prompt2aws` / SQLite files.
    let missing_ws = ws.join("never_initialized");
    let doc_empty = Command::new(bin)
        .env("PATH", &fake_bin_dir)
        .args(["--workspace"])
        .arg(&missing_ws)
        .args(["doctor", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        doc_empty.status.success(),
        "doctor failed: {}",
        String::from_utf8_lossy(&doc_empty.stderr)
    );
    assert!(!missing_ws.exists());
    let j: Value = serde_json::from_slice(&doc_empty.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(j["schema_version"], 1);
    assert_eq!(j["read_only"], true);
    assert_eq!(j["subprocesses_executed"], 0);
    assert_eq!(j["network_requests"], 0);
    assert_eq!(j["checks"]["database"]["state"], "not_initialized");
    assert_eq!(
        j["checks"]["iac_tools"]["terraform"]["status"],
        "found-not-executed"
    );
    assert_eq!(j["checks"]["iac_tools"]["terraform"]["found"], true);

    // 2. Human `doctor` output succeeds cleanly as well.
    let doc_human = Command::new(bin)
        .args(["--workspace"])
        .arg(&missing_ws)
        .args(["doctor"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(doc_human.status.success());
    assert!(String::from_utf8_lossy(&doc_human.stdout).contains("prompt2aws doctor"));
    assert!(!missing_ws.exists());

    // 3. Initialized workspace shows `database.state == "ready"` and `document_count == 1`.
    let init_doc = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "dr-doc",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(init_doc.status.success());

    let doc_ready = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["doctor", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(doc_ready.status.success());
    let jr: Value = serde_json::from_slice(&doc_ready.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(jr["checks"]["database"]["state"], "ready");
    assert_eq!(jr["checks"]["database"]["schema_version"], 9);
    assert_eq!(jr["checks"]["database"]["document_count"], 1);

    // 4. Blocking workspace path (regular file instead of directory) exits `1`.
    let file_ws = ws.join("not_a_dir.txt");
    assert!(fs::write(&file_ws, b"hi").is_ok());
    let doc_block = Command::new(bin)
        .args(["--workspace"])
        .arg(&file_ws)
        .args(["doctor", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(doc_block.status.code(), Some(1));

    // 5. `icons search --json`, `icons info` (JSON default), and `icons info --human`.
    let search_json = Command::new(bin)
        .args(["icons", "search", "s3", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(search_json.status.success());
    let sj: Value = serde_json::from_slice(&search_json.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(sj["results"].as_array().is_some_and(|a| !a.is_empty()));

    let info_default = Command::new(bin)
        .args(["icons", "info"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(info_default.status.success());
    let ij: Value = serde_json::from_slice(&info_default.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(ij.get("asset_mode").is_some());

    let info_human = Command::new(bin)
        .args(["icons", "info", "--human"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(info_human.status.success());
    assert!(String::from_utf8_lossy(&info_human.stdout).contains("Catalog origin"));

    let _ = fs::remove_dir_all(&ws);
}

#[test]
fn cli6_doc_id_parity_across_all_read_commands() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("doc_parity");

    let create_doc = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "parity-doc",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(create_doc.status.success());

    let tf_file = ws.join("sample.tf");
    assert!(fs::write(
        &tf_file,
        "resource \"aws_s3_bucket\" \"b\" {\n  bucket = \"x\"\n}\n"
    )
    .is_ok());

    for cmd_args in [
        vec!["validate", "--doc", "parity-doc", "--json"],
        vec!["fingerprint", "--doc", "parity-doc"],
        vec!["format", "--doc", "parity-doc"],
        vec!["layout", "--doc", "parity-doc", "--json"],
        vec!["render", "--doc", "parity-doc", "--format", "svg"],
        vec!["terraform", "--doc", "parity-doc", "--dry-run"],
        vec!["price", "--doc", "parity-doc", "--json"],
        vec!["simulate", "--doc", "parity-doc", "--json"],
        vec!["review", "--doc", "parity-doc", "--format", "json"],
        vec!["guardrails", "--doc", "parity-doc", "--json"],
    ] {
        let out = Command::new(bin)
            .args(["--workspace"])
            .arg(&ws)
            .args(&cmd_args)
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(
            out.status.success(),
            "command {:?} failed: code={:?} stderr={}",
            cmd_args,
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let sync_diff = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "diff", "--doc", "parity-doc", "--source"])
        .arg(&tf_file)
        .arg("--json")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        sync_diff.status.success(),
        "sync diff --doc failed: {}",
        String::from_utf8_lossy(&sync_diff.stderr)
    );

    let _ = fs::remove_dir_all(&ws);
}

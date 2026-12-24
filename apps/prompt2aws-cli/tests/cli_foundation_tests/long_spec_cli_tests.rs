//! CLI integration tests for `--prompt-file`, `--spec-mode`, `--max-pages`, path security,
//! and `--dry-run --json-report` (`Wave B7-3`).

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use p2a_ai::MAX_INPUT_BYTES;
use serde_json::Value;

fn temp_cli_dir(tag: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_b73_cli_{tag}_{nanos}"));
    let _ = fs::remove_dir_all(&dir);
    assert!(fs::create_dir_all(&dir).is_ok());
    dir
}

#[test]
fn cli_prompt_file_validation_and_dry_run_json_report() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let dir = temp_cli_dir("prompt_file");

    // 1. Help exposes new Wave B7-3 flags.
    let help = Command::new(bin)
        .args(["generate", "--help"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("--prompt-file"));
    assert!(help_text.contains("--spec-mode"));
    assert!(help_text.contains("--max-pages"));

    // 2. Reject simultaneous inline prompt and --prompt-file.
    let prd_path = dir.join("spec.md");
    assert!(fs::write(&prd_path, "# Web Tier\nBuild ALB and ECS Fargate with S3.").is_ok());
    let both = Command::new(bin)
        .current_dir(&dir)
        .args([
            "generate",
            "Inline prompt",
            "--prompt-file",
            "spec.md",
            "--dry-run",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!both.status.success());

    // 3. Reject '..' traversal, disallowed extension, and > 1 MiB file.
    let bad_trav = Command::new(bin)
        .current_dir(&dir)
        .args(["generate", "--prompt-file", "../outside.md", "--dry-run"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!bad_trav.status.success());

    let bad_ext_file = dir.join("spec.json");
    assert!(fs::write(&bad_ext_file, "{}").is_ok());
    let bad_ext = Command::new(bin)
        .current_dir(&dir)
        .args(["generate", "--prompt-file", "spec.json", "--dry-run"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!bad_ext.status.success());

    let huge_file = dir.join("huge.txt");
    assert!(fs::write(&huge_file, "a".repeat(MAX_INPUT_BYTES + 1)).is_ok());
    let too_big = Command::new(bin)
        .current_dir(&dir)
        .args(["generate", "--prompt-file", "huge.txt", "--dry-run"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!too_big.status.success());

    // 4. Reject absolute paths, UNC '\\?\...' paths, and symlink/junction escapes outside cwd.
    let abs_out = Command::new(bin)
        .current_dir(&dir)
        .args([
            "generate",
            "--prompt-file",
            &prd_path.to_string_lossy(),
            "--dry-run",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!abs_out.status.success());
    assert!(String::from_utf8_lossy(&abs_out.stderr).contains("workspace-relative"));

    let unc_path = format!("\\\\?\\{}", prd_path.display());
    let unc_out = Command::new(bin)
        .current_dir(&dir)
        .args(["generate", "--prompt-file", &unc_path, "--dry-run"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!unc_out.status.success());

    let outside = temp_cli_dir("outside");
    let outside_md = outside.join("leak.md");
    assert!(fs::write(&outside_md, "leaked secret").is_ok());
    #[cfg(unix)]
    let sym = std::os::unix::fs::symlink(&outside_md, dir.join("link.md"));
    #[cfg(windows)]
    let sym = std::os::windows::fs::symlink_file(&outside_md, dir.join("link.md"));
    if sym.is_ok() {
        let sym_out = Command::new(bin)
            .current_dir(&dir)
            .args(["generate", "--prompt-file", "link.md", "--dry-run"])
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(!sym_out.status.success());
    }

    #[cfg(windows)]
    {
        let junc_dir = dir.join("junc");
        let mk = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junc_dir.to_string_lossy(),
                &outside.to_string_lossy(),
            ])
            .output();
        if mk.as_ref().is_ok_and(|o| o.status.success()) {
            let junc_out = Command::new(bin)
                .current_dir(&dir)
                .args(["generate", "--prompt-file", "junc\\leak.md", "--dry-run"])
                .output()
                .ok()
                .unwrap_or_else(|| unreachable!());
            assert!(
                !junc_out.status.success(),
                "Windows NTFS junction must be rejected"
            );
            let _ = fs::remove_dir(&junc_dir);
        }
    }

    // 5. Valid --prompt-file + --spec-mode standard + --dry-run --json-report succeeds cleanly
    //    and outputs source_digest without echoing raw PRD.
    let ok_out = Command::new(bin)
        .current_dir(&dir)
        .args([
            "generate",
            "--prompt-file",
            "spec.md",
            "--provider",
            "mock",
            "--spec-mode",
            "standard",
            "--max-pages",
            "2",
            "--dry-run",
            "--json-report",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        ok_out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&ok_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&ok_out.stdout);
    let stderr = String::from_utf8_lossy(&ok_out.stderr);
    assert!(!stdout.contains("Build ALB and ECS Fargate with S3."));
    assert!(!stderr.contains("Build ALB and ECS Fargate with S3."));
    let report: Value = serde_json::from_str(&stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["committed"], false);
    assert!(report["source_digest"]
        .as_str()
        .unwrap_or_default()
        .starts_with("sha256:"));

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
}

//! Integration tests for `prompt2aws mcp-config` (`U11-1`):
//! validates all 4 client presets produce valid JSON, respect `--workspace`/`--db`/`--read-only`/`--toolsets`,
//! and NEVER create workspace directories, `.prompt2aws`, SQLite DBs, or external client config files.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir =
        std::env::temp_dir().join(format!("p2a_mcp_cfg_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    assert!(fs::create_dir_all(&dir).is_ok());
    dir
}

#[test]
fn mcp_config_prints_valid_json_for_all_four_clients_without_side_effects() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let root = temp_test_dir("presets");
    let nonexistent_ws = root.join("never_created_ws");
    let custom_db = root.join("custom_dir").join("custom.sqlite");

    for client in ["claude", "cursor", "windsurf", "antigravity"] {
        let out = Command::new(bin)
            .current_dir(&root)
            .args([
                "mcp-config",
                "--client",
                client,
                "--workspace",
                &nonexistent_ws.to_string_lossy(),
                "--db",
                &custom_db.to_string_lossy(),
            ])
            .env_remove("P2A_WORKSPACE_DIR")
            .env_remove("P2A_DB_PATH")
            .env_remove("P2A_CATALOG_DIR")
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());

        assert!(
            out.status.success(),
            "mcp-config --client {client} failed: stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr_text = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr_text.contains("Target config ("),
            "expected OS-aware config path hint on stderr for {client}: {stderr_text}"
        );

        let parsed_res = serde_json::from_slice::<Value>(&out.stdout);
        assert!(
            parsed_res.is_ok(),
            "invalid JSON for client {client}: {:?}",
            parsed_res.err()
        );
        let parsed = parsed_res.ok().unwrap_or_else(|| unreachable!());
        let server = &parsed["mcpServers"]["prompt2aws"];
        assert_eq!(server["command"], "prompt2aws-mcp");

        let args: Vec<&str> = server["args"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(args[0], "--workspace");
        assert_eq!(PathBuf::from(args[1]), nonexistent_ws);
        assert_eq!(args[2], "--db");
        assert_eq!(PathBuf::from(args[3]), custom_db);
    }

    // Must never create workspace, DB, or client config directories/files on disk.
    assert!(!nonexistent_ws.exists());
    assert!(!custom_db.exists());
    assert!(!root.join(".prompt2aws").exists());
    assert!(!root.join(".cursor").exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mcp_config_supports_default_db_resolution_read_only_toolsets_and_rejects_bad_client() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let root = temp_test_dir("options");

    // Global flags before subcommand + optional --read-only & --toolsets
    let out = Command::new(bin)
        .current_dir(&root)
        .args([
            "--workspace",
            "./rel-ws",
            "mcp-config",
            "--client",
            "cursor",
            "--read-only",
            "--toolsets",
            "core,eca",
        ])
        .env_remove("P2A_WORKSPACE_DIR")
        .env_remove("P2A_DB_PATH")
        .env_remove("P2A_CATALOG_DIR")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    let parsed: Value = serde_json::from_slice(&out.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let args: Vec<&str> = parsed["mcpServers"]["prompt2aws"]["args"]
        .as_array()
        .unwrap_or_else(|| unreachable!())
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(args[0], "--workspace");
    assert!(PathBuf::from(args[1]).is_absolute());
    assert!(args[1].ends_with("rel-ws"));
    assert_eq!(args[2], "--db");
    assert_eq!(
        PathBuf::from(args[3]),
        PathBuf::from(args[1])
            .join(".prompt2aws")
            .join("prompt2aws.sqlite")
    );
    assert!(args.contains(&"--read-only"));
    assert!(args.windows(2).any(|w| w == ["--toolsets", "core,eca"]));

    // Invalid toolset fails cleanly with non-zero exit code.
    let bad_ts = Command::new(bin)
        .current_dir(&root)
        .args([
            "mcp-config",
            "--client",
            "windsurf",
            "--toolsets",
            "nonexistent",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_ts.status.code(), Some(1));

    // Invalid client fails clap parsing with code 2.
    let bad_client = Command::new(bin)
        .current_dir(&root)
        .args(["mcp-config", "--client", "unknown-client"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_client.status.code(), Some(2));

    let _ = fs::remove_dir_all(&root);
}

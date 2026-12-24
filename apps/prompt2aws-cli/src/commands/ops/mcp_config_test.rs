use std::path::{Path, PathBuf};

use super::mcp_config::{build_mcp_config_json, McpProfileArg};
use super::mcp_config_clients::McpClientPreset;
use crate::cli_types::GlobalCliArgs;

#[test]
fn builds_valid_json_for_all_ten_clients_and_profiles() {
    let global = GlobalCliArgs {
        workspace: Some(PathBuf::from("./demo-ws")),
        ..Default::default()
    };
    let cwd = Path::new("/tmp/repo");
    for client in [
        McpClientPreset::Claude,
        McpClientPreset::Cursor,
        McpClientPreset::Windsurf,
        McpClientPreset::Antigravity,
        McpClientPreset::ClaudeCode,
        McpClientPreset::Codex,
        McpClientPreset::GeminiCli,
    ] {
        let val = build_mcp_config_json(client, &global, false, None, None, None, cwd)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let srv = &val["mcpServers"]["prompt2aws"];
        assert_eq!(srv["command"], "prompt2aws-mcp");
        let args: Vec<&str> = srv["args"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(args[0], "--workspace");
        assert_eq!(args[2], "--db");
        assert!(args.windows(2).any(|w| w == ["--profile", "architect"]));
    }

    let vs = build_mcp_config_json(
        McpClientPreset::Vscode,
        &global,
        true,
        Some("eca,core"),
        Some(McpProfileArg::Reviewer),
        None,
        cwd,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let srv = &vs["servers"]["prompt2aws"];
    assert_eq!(srv["type"], "stdio");
    assert_eq!(srv["command"], "prompt2aws-mcp");
    let args: Vec<&str> = srv["args"]
        .as_array()
        .unwrap_or_else(|| unreachable!())
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(args.windows(2).any(|w| w == ["--profile", "reviewer"]));
    assert!(args.windows(2).any(|w| w == ["--toolsets", "eca,core"]));
}

#[test]
fn rejects_invalid_toolset_name() {
    let global = GlobalCliArgs::default();
    let err = build_mcp_config_json(
        McpClientPreset::Cursor,
        &global,
        true,
        Some("core,bogus"),
        None,
        None,
        Path::new("/tmp/repo"),
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(err.code, 1);
    assert!(err.message.contains("unknown toolset"));
}

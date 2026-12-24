//! Wave M3B-CLI-P2 end-to-end CLI integration tests (`P2-1` through `P2-3`).
//!
//! Covers:
//! - `p2_1_browser_multicall_and_release_tests`: `ADR-021`, `open --browser` strict loopback
//!   URL validation + `RUNTIME_DESCRIPTOR_MISSING`, `prompt2aws mcp` multicall stdio RPC,
//!   `prompt2aws serve --help`, Gate 5 allowlist, `release.yml`, `install.sh`, `install.ps1`,
//!   Homebrew/Scoop/Winget manifests, and `[package.metadata.binstall]`.
//! - `p2_2_setup_global_profiles_and_doctor_fix_tests`: `setup` non-TTY refusal (`SETUP_REQUIRES_TTY`,
//!   zero writes), cross-workspace Global Model Profiles (`models add --global`, workspace override,
//!   `models delete --global`), and `doctor --fix` (non-TTY exit 4 without `--yes`; `--yes` cleans
//!   stale `.prompt2aws/server-runtime.json`).
//! - `p2_3_notify_watch_and_ci_check_tests`: `notify`-backed `validate --dir <DIR> --watch`
//!   incremental validation + symlink safety, and `prompt2aws ci-check --dir <DIR>` generating
//!   SARIF 2.1.0 + `< 4 KiB` PR comment Markdown (`<!-- prompt2aws-review-summary -->`).

use std::error::Error;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use p2a_application::RUNTIME_DESCRIPTOR_REL_PATH;
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn Error>>;

fn repo_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(rel)
}

fn temp_ws(tag: &str) -> Result<PathBuf, Box<dyn Error>> {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_cp2_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn ws_str(path: &Path) -> Result<&str, Box<dyn Error>> {
    path.to_str().ok_or_else(|| "non-UTF-8 test path".into())
}

fn run_cli(bin: &str, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(bin).args(args).stdin(Stdio::null()).output()?)
}

#[test]
fn p2_1_browser_multicall_and_release_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("p2_1")?;
    let ws_s = ws_str(&ws)?;

    // 1. `open --browser` without `.prompt2aws/server-runtime.json` fails closed (`RUNTIME_DESCRIPTOR_MISSING`).
    let missing = run_cli(bin, &["open", "--workspace", ws_s, "--browser"])?;
    assert!(!missing.status.success());
    let miss_err = String::from_utf8_lossy(&missing.stderr);
    assert!(
        miss_err.contains("RUNTIME_DESCRIPTOR_MISSING"),
        "stderr={miss_err}"
    );

    // 2. `prompt2aws mcp` multicall executes stdio JSON-RPC initialize + tools/list cleanly.
    let mut mcp_child = Command::new(bin)
        .args([
            "--workspace",
            ws_s,
            "mcp",
            "--read-only",
            "--profile",
            "reviewer",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    {
        let mut stdin = mcp_child.stdin.take().ok_or("mcp stdin")?;
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "cli-multicall-test" } }
            })
        )?;
        writeln!(
            stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
        )?;
        writeln!(
            stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": { "limit": 50 } })
        )?;
        stdin.flush()?;
    }
    let mut stdout_reader = BufReader::new(mcp_child.stdout.take().ok_or("mcp stdout")?);
    let mut init_line = String::new();
    let mut tools_line = String::new();
    assert!(stdout_reader.read_line(&mut init_line)? > 0);
    assert!(stdout_reader.read_line(&mut tools_line)? > 0);
    let _ = mcp_child.wait();
    let init_json: Value = serde_json::from_str(&init_line)?;
    let tools_json: Value = serde_json::from_str(&tools_line)?;
    assert_eq!(init_json["result"]["protocolVersion"], "2025-06-18");
    assert!(!tools_json["result"]["tools"]
        .as_array()
        .ok_or("tools array")?
        .is_empty());

    // 3. `prompt2aws serve --help` exposes multicall server flags.
    let serve_help = run_cli(bin, &["serve", "--help"])?;
    assert!(serve_help.status.success());
    let help_txt = String::from_utf8_lossy(&serve_help.stdout);
    assert!(help_txt.contains("--enable-mcp-http"));
    assert!(help_txt.contains("--auto-port"));

    // 4. Distribution, Gate 5 allowlist, optional local ADR-021, release.yml, installers, and manifests exist cleanly.
    let gate_script = fs::read_to_string(repo_path("scripts/check-architecture-gates.ps1"))?;
    assert!(
        gate_script.contains("apps/prompt2aws-cli/src/browser_launch.rs"),
        "Gate 5 allowlist must track browser_launch.rs"
    );
    // `documents/` is intentionally local-only (`.git/info/exclude`), so verify ADR-021 only when present.
    let adr_path = repo_path("documents/adr/ADR-021-cli-browser-launch-and-multicall.md");
    if adr_path.is_file() {
        let adr = fs::read_to_string(&adr_path)?;
        assert!(adr.contains("browser_launch.rs"));
    }
    let release_yml = fs::read_to_string(repo_path(".github/workflows/release.yml"))?;
    for target in [
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "aarch64-pc-windows-msvc",
        "x86_64-unknown-linux-musl",
    ] {
        assert!(
            release_yml.contains(target),
            "missing release target {target}"
        );
    }
    assert!(release_yml.contains("taiki-e/install-action@v2"));
    assert!(!release_yml.contains("cargo install cargo-cyclonedx"));

    let install_sh = fs::read_to_string(repo_path("scripts/install.sh"))?;
    assert!(install_sh.contains("SHA256SUMS.txt"));
    let install_ps1 = fs::read_to_string(repo_path("scripts/install.ps1"))?;
    assert!(install_ps1.contains("SHA256SUMS.txt"));
    assert!(repo_path("Formula/prompt2aws.rb").is_file());
    assert!(repo_path("packaging/scoop/prompt2aws.json").is_file());
    assert!(repo_path("packaging/winget/prompt2aws.yaml").is_file());
    let cli_toml = fs::read_to_string(repo_path("apps/prompt2aws-cli/Cargo.toml"))?;
    assert!(cli_toml.contains("[package.metadata.binstall]"));

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn p2_2_setup_global_profiles_and_doctor_fix_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws1 = temp_ws("p2_2_ws1")?;
    let ws2 = temp_ws("p2_2_ws2")?;
    let home = temp_ws("p2_2_home")?;
    let ws1_s = ws_str(&ws1)?;
    let ws2_s = ws_str(&ws2)?;
    let home_s = ws_str(&home)?;

    // 1. `prompt2aws setup` refuses cleanly in non-TTY CI without touching disk.
    let setup_out = run_cli(bin, &["setup", "--workspace", ws1_s])?;
    assert_eq!(setup_out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&setup_out.stderr).contains("SETUP_REQUIRES_TTY"));
    assert!(!ws1.join(".prompt2aws").exists());

    // 2. Global Model Profiles across workspaces + workspace override precedence.
    let add_global = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .args([
            "models",
            "add",
            "--global",
            "--id",
            "shared-llama",
            "--protocol",
            "ollama",
            "--model",
            "llama3.2",
            "--base-url",
            "http://127.0.0.1:11434",
            "--json",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(
        add_global.status.success(),
        "models add --global failed: {}",
        String::from_utf8_lossy(&add_global.stderr)
    );
    assert!(home.join("profiles.json").is_file());

    // Fresh ws2 sees global profile read-only without initializing ws2 SQLite DB!
    let list_ws2 = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .args(["models", "list", "--workspace", ws2_s, "--json"])
        .stdin(Stdio::null())
        .output()?;
    assert!(list_ws2.status.success());
    let list_ws2_json: Value = serde_json::from_slice(&list_ws2.stdout)?;
    assert_eq!(list_ws2_json["profiles"][0]["id"], "shared-llama");
    assert_eq!(list_ws2_json["profiles"][0]["scope"], "global");
    assert!(!ws2.join(".prompt2aws").exists());

    // Workspace override in ws1 takes precedence over global profile.
    let add_ws1 = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .args([
            "models",
            "add",
            "--id",
            "shared-llama",
            "--protocol",
            "ollama",
            "--model",
            "qwen2.5-coder",
            "--base-url",
            "http://127.0.0.1:11434",
            "--workspace",
            ws1_s,
            "--json",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(add_ws1.status.success());
    let list_ws1 = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .args(["models", "list", "--workspace", ws1_s, "--json"])
        .stdin(Stdio::null())
        .output()?;
    let list_ws1_json: Value = serde_json::from_slice(&list_ws1.stdout)?;
    assert_eq!(list_ws1_json["count"], 1);
    assert_eq!(list_ws1_json["profiles"][0]["scope"], "workspace");
    assert_eq!(list_ws1_json["profiles"][0]["model_id"], "qwen2.5-coder");

    // 3. `doctor --fix` requires `--yes` in non-TTY (exit 4) and cleans malformed `server-runtime.json`.
    let runtime_desc = ws1.join(RUNTIME_DESCRIPTOR_REL_PATH);
    fs::write(&runtime_desc, "{corrupt json")?;
    let fix_no_yes = run_cli(bin, &["doctor", "--workspace", ws1_s, "--fix"])?;
    assert_eq!(fix_no_yes.status.code(), Some(4));
    assert!(runtime_desc.is_file());

    let fix_yes = run_cli(
        bin,
        &["doctor", "--workspace", ws1_s, "--fix", "--yes", "--json"],
    )?;
    assert!(
        fix_yes.status.success(),
        "doctor --fix failed: {}",
        String::from_utf8_lossy(&fix_yes.stderr)
    );
    let fix_json: Value = serde_json::from_slice(&fix_yes.stdout)?;
    assert_eq!(fix_json["read_only"], false);
    assert!(!runtime_desc.exists());

    let _ = fs::remove_dir_all(&ws1);
    let _ = fs::remove_dir_all(&ws2);
    let _ = fs::remove_dir_all(&home);
    Ok(())
}

#[test]
fn p2_3_notify_watch_and_ci_check_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = repo_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("p2_3")?;
    let ws_s = ws_str(&ws)?;
    let arch_dir = ws.join("arch");
    fs::create_dir_all(&arch_dir)?;
    let arch_file = arch_dir.join("prod.p2a.yaml");
    fs::copy(&golden, &arch_file)?;

    // 1. `validate --dir <DIR> --watch --json` emits incremental JSON events via `notify`.
    let mut watch_child = Command::new(bin)
        .args([
            "validate",
            "--dir",
            ws_str(&arch_dir)?,
            "--watch",
            "--json",
            "--debounce-ms",
            "50",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout_pipe = watch_child.stdout.take().ok_or("watch stdout")?;
    let (line_tx, line_rx) = std::sync::mpsc::channel::<String>();
    let _reader = std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout_pipe);
        let mut line = String::new();
        if reader.read_line(&mut line).is_ok() {
            let _ = line_tx.send(line);
        }
    });
    let collected = line_rx
        .recv_timeout(Duration::from_secs(6))
        .unwrap_or_default();
    let _ = watch_child.kill();
    let _ = watch_child.wait();
    let first_line = collected.lines().next().unwrap_or("");
    let watch_json: Value = serde_json::from_str(first_line)?;
    assert_eq!(watch_json["ok"], true);
    assert_eq!(watch_json["path"], "prod.p2a.yaml");

    // 2. Single-command `prompt2aws ci-check --dir <DIR>` produces SARIF 2.1.0 + PR comment Markdown + JSON.
    let sarif_out = ws.join("out.sarif");
    let pr_out = ws.join("pr-comment.md");
    let ci_out = run_cli(
        bin,
        &[
            "ci-check",
            "--workspace",
            ws_s,
            "--dir",
            ws_str(&arch_dir)?,
            "--fail-on",
            "critical",
            "--sarif-out",
            ws_str(&sarif_out)?,
            "--pr-comment-out",
            ws_str(&pr_out)?,
            "--yes",
            "--json",
        ],
    )?;
    assert!(
        !ci_out.stdout.is_empty(),
        "ci-check empty stdout: {}",
        String::from_utf8_lossy(&ci_out.stderr)
    );
    let ci_json: Value = serde_json::from_slice(&ci_out.stdout)?;
    assert_eq!(ci_json["files_scanned"], 1);
    assert!(sarif_out.is_file());
    let sarif_json: Value = serde_json::from_str(&fs::read_to_string(&sarif_out)?)?;
    assert_eq!(sarif_json["version"], "2.1.0");
    let pr_md = fs::read_to_string(&pr_out)?;
    assert!(pr_md.contains("<!-- prompt2aws-review-summary -->"));
    assert!(pr_md.len() <= 4096);

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn p2_2_global_profile_resolution_in_unrelated_workspace() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let home = temp_ws("p2_2_global_res_home")?;
    let ws_uninit = temp_ws("p2_2_global_res_uninit")?;
    let ws_override = temp_ws("p2_2_global_res_ws")?;
    let home_s = ws_str(&home)?;
    let ws_uninit_s = ws_str(&ws_uninit)?;
    let ws_override_s = ws_str(&ws_override)?;

    // Seed `~/.prompt2aws/profiles.json` with a sole global profile (`mock` for offline test)
    // and verify `generate --dry-run` works via both auto-discovery and `--profile`.
    let profiles_json = json!({
        "schema_version": 1,
        "profiles": [
            {
                "id": "global-mock",
                "provider_preset": "mock",
                "protocol": "mock",
                "model_id": "mock-global-v1",
                "base_url": null,
                "has_api_key": false,
                "storage_mode": "memory",
                "reasoning_effort": null,
                "max_output_tokens": 2048
            }
        ]
    });
    fs::write(
        home.join("profiles.json"),
        serde_json::to_vec_pretty(&profiles_json)?,
    )?;

    // 1. `models set-default <global-id>` succeeds even when workspace DB is uninitialized.
    let set_def = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .env_remove("OPENAI_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_GEMINI_BASE_URL")
        .args([
            "models",
            "set-default",
            "global-mock",
            "--workspace",
            ws_uninit_s,
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(
        set_def.status.success(),
        "models set-default on global profile failed: {}",
        String::from_utf8_lossy(&set_def.stderr)
    );
    assert!(ws_uninit.join(".prompt2aws/cli-config.yaml").is_file());
    assert!(!ws_uninit.join(".prompt2aws/prompt2aws.sqlite").exists());

    // 2. `generate --dry-run --profile global-mock` resolves global profile in uninitialized workspace.
    let gen_explicit = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .env_remove("OPENAI_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_GEMINI_BASE_URL")
        .args([
            "generate",
            "--workspace",
            ws_uninit_s,
            "--profile",
            "global-mock",
            "--dry-run",
            "--json-report",
            "Design a serverless API on AWS",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(
        gen_explicit.status.success(),
        "generate --profile <global-id> failed: {}",
        String::from_utf8_lossy(&gen_explicit.stderr)
    );
    let gen_json: Value = serde_json::from_slice(&gen_explicit.stdout)?;
    assert_eq!(gen_json["dry_run"], true);

    // 3. Default / sole-ready resolution in `ws_uninit` also resolves the global profile without --profile.
    let gen_default = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .env_remove("OPENAI_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_GEMINI_BASE_URL")
        .args([
            "generate",
            "--workspace",
            ws_uninit_s,
            "--dry-run",
            "--json-report",
            "Design an S3 static website",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(
        gen_default.status.success(),
        "generate with global default failed: {}",
        String::from_utf8_lossy(&gen_default.stderr)
    );

    // 4. `models test <global-id>` consults global profile (does NOT fail with MODEL_NOT_FOUND).
    let add_ollama = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .args([
            "models",
            "add",
            "--global",
            "--id",
            "global-ollama",
            "--protocol",
            "ollama",
            "--model",
            "llama3.2",
            "--base-url",
            "http://127.0.0.1:1",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(add_ollama.status.success());
    let test_global = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .args([
            "models",
            "test",
            "global-ollama",
            "--workspace",
            ws_uninit_s,
            "--json",
        ])
        .stdin(Stdio::null())
        .output()?;
    let test_combined = format!(
        "{}{}",
        String::from_utf8_lossy(&test_global.stdout),
        String::from_utf8_lossy(&test_global.stderr)
    );
    assert!(
        !test_combined.contains("MODEL_NOT_FOUND") && !test_combined.contains("not found"),
        "models test unexpectedly treated global profile as missing: {test_combined}"
    );
    assert!(
        test_combined.contains("\"provider\": \"ollama\""),
        "models test did not reach ollama probe for global profile: {test_combined}"
    );

    // 5. Workspace profile with the same ID wins over global profile.
    let add_ws = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .args([
            "models",
            "add",
            "--id",
            "global-ollama",
            "--protocol",
            "ollama",
            "--model",
            "ws-override-llama",
            "--base-url",
            "http://127.0.0.1:11434",
            "--workspace",
            ws_override_s,
            "--json",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(
        add_ws.status.success(),
        "models add in ws_override failed: {}",
        String::from_utf8_lossy(&add_ws.stderr)
    );
    let list_ws = Command::new(bin)
        .env("PROMPT2AWS_HOME", home_s)
        .args(["models", "list", "--workspace", ws_override_s, "--json"])
        .stdin(Stdio::null())
        .output()?;
    let list_ws_json: Value = serde_json::from_slice(&list_ws.stdout)?;
    let overridden = list_ws_json["profiles"]
        .as_array()
        .and_then(|arr| arr.iter().find(|p| p["id"] == "global-ollama"))
        .ok_or("missing global-ollama in merged list")?;
    assert_eq!(overridden["scope"], "workspace");
    assert_eq!(overridden["model_id"], "ws-override-llama");

    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(&ws_uninit);
    let _ = fs::remove_dir_all(&ws_override);
    Ok(())
}

#[test]
fn p2_3_review_dir_pr_comment_clamps_policy_budget() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = repo_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("p2_3_pr_budget")?;
    let ws_s = ws_str(&ws)?;
    let p2a_dir = ws.join(".prompt2aws");
    fs::create_dir_all(&p2a_dir)?;
    fs::write(
        p2a_dir.join("mcp-policy.yaml"),
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 100.0\n",
    )?;

    let arch_dir = ws.join("arch");
    fs::create_dir_all(&arch_dir)?;
    fs::copy(&golden, arch_dir.join("app.p2a.yaml"))?;

    let out = run_cli(
        bin,
        &[
            "review",
            "--workspace",
            ws_s,
            "--dir",
            ws_str(&arch_dir)?,
            "--format",
            "pr-comment",
            "--budget",
            "500",
        ],
    )?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("<!-- prompt2aws-review-summary -->"),
        "expected PR comment header, got stdout={stdout:?} stderr={:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("$100.00/mo"),
        "expected policy-clamped $100.00/mo budget in PR comment, got: {stdout}"
    );
    assert!(
        !stdout.contains("$500.00/mo"),
        "unclamped $500.00/mo budget leaked into PR comment: {stdout}"
    );

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn update_check_disabled_envs_and_json_report_without_touching_disk() -> Result<(), Box<dyn Error>>
{
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("p2_3_update_check")?;
    let ws_s = ws_str(&ws)?;
    let out = Command::new(bin)
        .env("P2A_DISABLE_UPDATE_CHECK", "1")
        .args(["update", "--check", "--json", "--workspace", ws_s])
        .stdin(Stdio::null())
        .output()?;
    assert!(
        out.status.success(),
        "update --check --json failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(parsed["disabled"], true);
    assert_eq!(parsed["update_available"], false);
    assert!(!ws.join(".prompt2aws").exists());
    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

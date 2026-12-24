//! Wave CM-2 end-to-end CLI integration tests (`C2-1` through `C2-5`).

use std::error::Error;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use serde_json::Value;

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_path(rel: &str) -> PathBuf {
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
    let dir = std::env::temp_dir().join(format!("p2a_cm2_{tag}_{}_{nanos}", std::process::id()));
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

fn parse_json(bytes: &[u8]) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::from_slice(bytes)?)
}

fn now_secs() -> Result<u64, Box<dyn Error>> {
    const ACTIVE_EPOCH_SECS: u64 = 4_102_444_800;
    Ok(ACTIVE_EPOCH_SECS)
}

#[test]
fn c2_1_completions_generates_scripts_for_all_shells_without_side_effects() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("c2_1")?;
    let nonexistent_ws = ws.join("never_created");
    let nw_s = ws_str(&nonexistent_ws)?;

    for shell in ["powershell", "bash", "zsh", "fish", "elvish"] {
        let out = run_cli(bin, &["--workspace", nw_s, "completions", shell])?;
        assert!(
            out.status.success(),
            "completions {shell} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty(), "unexpected stderr for {shell}");
        let script = String::from_utf8(out.stdout)?;
        assert!(!script.is_empty());
        assert!(script.contains("render"));
        assert!(script.contains("distill"));
        assert!(script.contains("proposals"));
        assert!(script.contains("mcp-config"));
    }
    assert!(!nonexistent_ws.exists());
    assert!(!ws.join(".prompt2aws").exists());

    let bad = run_cli(bin, &["completions", "cmd-exe"])?;
    assert_eq!(bad.status.code(), Some(2));
    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c2_2_watch_rejects_invalid_targets_and_updates_svg_live() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_s = ws_str(&golden)?;
    let ws = temp_ws("c2_2")?;
    let out_svg = ws.join("live.svg");
    let out_svg_s = ws_str(&out_svg)?;

    // Reject stdin, missing --out, --dir, and out-of-range --interval-ms (while --doc --watch now runs and reports DB_NOT_INITIALIZED = exit 4 when uninitialized)
    for (bad_args, expected_code) in [
        (vec!["render", "-", "--watch", "--out", out_svg_s], 2),
        (
            vec!["render", "--doc", "d1", "--watch", "--out", out_svg_s],
            4,
        ),
        (vec!["render", golden_s, "--watch"], 2),
        (vec!["validate", "-", "--watch"], 2),
        (vec!["validate", "--doc", "d1", "--watch"], 2),
        (
            vec!["validate", golden_s, "--watch", "--interval-ms", "50"],
            2,
        ),
        (
            vec![
                "render",
                golden_s,
                "--watch",
                "--out",
                out_svg_s,
                "--interval-ms",
                "50",
            ],
            2,
        ),
        (
            vec!["validate", golden_s, "--watch", "--interval-ms", "9999"],
            2,
        ),
    ] {
        let out = run_cli(bin, &bad_args)?;
        assert_eq!(out.status.code(), Some(expected_code), "args={bad_args:?}");
    }

    // Existing --out without --yes must exit 4 upfront without touching file
    fs::write(&out_svg, b"<svg>keep</svg>")?;
    let no_yes = run_cli(bin, &["render", golden_s, "--watch", "--out", out_svg_s])?;
    assert_eq!(no_yes.status.code(), Some(4));
    assert_eq!(fs::read(&out_svg)?, b"<svg>keep</svg>");

    // Live binary watch: initial export -> broken YAML preserves valid SVG -> valid edit updates SVG
    let watched_yaml = ws.join("arch.p2a.yaml");
    let base_yaml = fs::read_to_string(&golden)?;
    fs::write(&watched_yaml, &base_yaml)?;
    let _ = fs::remove_file(&out_svg);

    let mut child = Command::new(bin)
        .args([
            "render",
            ws_str(&watched_yaml)?,
            "--format",
            "svg",
            "--out",
            out_svg_s,
            "--watch",
            "--interval-ms",
            "200",
            "--yes",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;

    let stderr_pipe = child.stderr.take().ok_or("watch stderr")?;
    let (line_tx, line_rx) = std::sync::mpsc::channel::<String>();
    let _reader = std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr_pipe);
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
            let _ = line_tx.send(line.clone());
            line.clear();
        }
    });
    let mut saw_watching = false;
    let mut saw_error = false;
    let mut saw_updated = false;
    let mut initial_bytes: Option<Vec<u8>> = None;
    while let Ok(line) = line_rx.recv_timeout(Duration::from_secs(6)) {
        if line.contains("watching '") && !saw_watching {
            saw_watching = true;
            initial_bytes = Some(fs::read(&out_svg)?);
            // Write invalid YAML: existing valid SVG must remain intact
            fs::write(&watched_yaml, "invalid: [yaml")?;
        } else if line.contains("[watch] validation/parse error") && saw_watching && !saw_error {
            saw_error = true;
            let before = initial_bytes.as_deref().unwrap_or_default();
            assert_eq!(fs::read(&out_svg)?, before);
            // Modify valid YAML container label so rendered SVG bytes deterministically change
            let updated_yaml = base_yaml.replace("Web UI component", "Web UI Watch V2");
            assert_ne!(updated_yaml, base_yaml);
            fs::write(&watched_yaml, updated_yaml)?;
        } else if line.contains("updated '") && saw_error && !saw_updated {
            saw_updated = true;
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let changed = saw_watching
        && saw_error
        && saw_updated
        && initial_bytes
            .as_deref()
            .is_some_and(|b| fs::read(&out_svg).map(|cur| cur != b).unwrap_or(false));
    assert!(
        changed,
        "watch mode did not update SVG after valid YAML save"
    );

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c2_3_batch_dir_sarif_pr_comment_out_and_fail_on() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("c2_3")?;
    let batch_dir = ws.join("architectures");
    let sub_dir = batch_dir.join("prod");
    fs::create_dir_all(&sub_dir)?;

    let base_yaml = fs::read_to_string(&golden)?;
    let doc_a = batch_dir.join("a.p2a.yaml");
    let doc_b = sub_dir.join("b.p2a.yml");
    let doc_c = sub_dir.join("c.p2a.json");
    fs::write(&doc_a, &base_yaml)?;
    fs::write(&doc_b, &base_yaml)?;
    let parsed_doc = p2a_schema::parse_yaml(&base_yaml)?;
    fs::write(&doc_c, p2a_schema::to_canonical_json(&parsed_doc)?)?;

    // 1. validate --dir --json on 3 valid files -> exit 0
    let val_ok = run_cli(bin, &["validate", "--dir", ws_str(&batch_dir)?, "--json"])?;
    assert!(
        val_ok.status.success(),
        "validate --dir failed: {}",
        String::from_utf8_lossy(&val_ok.stderr)
    );
    let vj = parse_json(&val_ok.stdout)?;
    assert_eq!(vj["files_scanned"], 3);
    assert_eq!(vj["passed"], 3);
    assert_eq!(vj["failed"], 0);

    // 2. review --dir --format sarif --out out.sarif --fail-on high --yes (with low budget to trigger finding)
    let sarif_out = ws.join("out.sarif");
    let rev_sarif = run_cli(
        bin,
        &[
            "review",
            "--dir",
            ws_str(&batch_dir)?,
            "--budget",
            "10",
            "--format",
            "sarif",
            "--out",
            ws_str(&sarif_out)?,
            "--fail-on",
            "high",
            "--yes",
        ],
    )?;
    assert_eq!(rev_sarif.status.code(), Some(1));
    assert!(
        sarif_out.is_file(),
        "SARIF --out must be written BEFORE exit 1"
    );
    let sarif_json = parse_json(&fs::read(&sarif_out)?)?;
    assert_eq!(sarif_json["version"], "2.1.0");
    let run = &sarif_json["runs"][0];
    assert_eq!(run["properties"]["files_scanned"], 3);
    let uris: Vec<&str> = run["results"]
        .as_array()
        .ok_or("missing sarif results")?
        .iter()
        .filter_map(|r| r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"].as_str())
        .collect();
    assert!(uris.contains(&"a.p2a.yaml"));
    assert!(uris.contains(&"prod/b.p2a.yml"));
    assert!(uris.contains(&"prod/c.p2a.json"));
    assert!(!uris.iter().any(|u| u.contains('\\')));

    // Deduplicated driver.rules check
    let rules = run["tool"]["driver"]["rules"]
        .as_array()
        .ok_or("missing driver.rules")?;
    let mut seen_rule_ids = std::collections::BTreeSet::new();
    for r in rules {
        let id = r["id"].as_str().ok_or("missing rule id")?;
        assert!(
            seen_rule_ids.insert(id.to_string()),
            "duplicate rule id {id}"
        );
    }

    // 3. review --format pr-comment < 4 KiB, marker, 6 pillars, est_monthly_usd, redacted
    let pr_out = run_cli(
        bin,
        &[
            "review",
            "--dir",
            ws_str(&batch_dir)?,
            "--budget",
            "10",
            "--format",
            "pr-comment",
        ],
    )?;
    assert!(pr_out.status.success());
    let pr_md = String::from_utf8(pr_out.stdout)?;
    assert!(pr_md.starts_with("<!-- prompt2aws-review-summary -->"));
    assert!(pr_md.len() < 4096, "pr-comment must stay < 4 KiB");
    assert!(pr_md.contains("est_monthly_usd"));
    for pillar in [
        "Operational Excellence",
        "Security",
        "Reliability",
        "Performance Efficiency",
        "Cost Optimization",
        "Sustainability",
    ] {
        assert!(pr_md.contains(pillar), "missing pillar {pillar}");
    }

    // 3b. guardrails --dir --json --out writes report BEFORE exiting 1
    let gr_out = ws.join("guardrails_batch.json");
    let gr_batch = run_cli(
        bin,
        &[
            "guardrails",
            "--dir",
            ws_str(&batch_dir)?,
            "--strict",
            "--budget",
            "10",
            "--json",
            "--out",
            ws_str(&gr_out)?,
            "--yes",
        ],
    )?;
    assert_eq!(gr_batch.status.code(), Some(1));
    assert!(
        gr_out.is_file(),
        "guardrails --out must be written BEFORE exit 1"
    );
    let gr_batch_json = parse_json(&fs::read(&gr_out)?)?;
    assert_eq!(gr_batch_json["mode"], "batch_dir");
    assert_eq!(gr_batch_json["files_scanned"], 3);
    assert_eq!(gr_batch_json["guardrail_passed"], false);

    // 4. Waived findings do NOT trigger --fail-on
    let single_rev = run_cli(
        bin,
        &[
            "review",
            ws_str(&doc_a)?,
            "--budget",
            "10",
            "--format",
            "json",
        ],
    )?;
    let single_json = parse_json(&single_rev.stdout)?;
    let now = now_secs()?;
    let waivers: Vec<Value> = single_json["review"]["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|f| f["status"] == "open")
        .enumerate()
        .map(|(i, f)| {
            serde_json::json!({
                "waiver_id": format!("w-cm2-{i}"),
                "finding_id": f["finding_id"],
                "reason": "Approved in test with secret sk-proj-DoNotLeakThisWaiverSecret99",
                "owner": "sec",
                "created_at_epoch_secs": now.saturating_sub(60),
                "expires_at_epoch_secs": now.saturating_add(3600),
                "approved_by": "lead",
                "source_revision": 1
            })
        })
        .collect();
    let waivers_file = ws.join("waivers.json");
    fs::write(&waivers_file, serde_json::to_string_pretty(&waivers)?)?;
    let waived_pass = run_cli(
        bin,
        &[
            "review",
            ws_str(&doc_a)?,
            "--budget",
            "10",
            "--waivers",
            ws_str(&waivers_file)?,
            "--fail-on",
            "low",
            "--format",
            "pr-comment",
        ],
    )?;
    assert!(waived_pass.status.success());
    assert!(!String::from_utf8_lossy(&waived_pass.stdout).contains("sk-proj-DoNotLeak"));

    // 5. Unreadable/malformed file in --dir produces per-file diagnostic instead of aborting silently
    let bad_file = sub_dir.join("broken.p2a.yaml");
    fs::write(&bad_file, "not: [valid: yaml")?;
    let bad_sarif = ws.join("bad_batch.sarif");
    let rev_bad = run_cli(
        bin,
        &[
            "review",
            "--dir",
            ws_str(&batch_dir)?,
            "--format",
            "sarif",
            "--out",
            ws_str(&bad_sarif)?,
            "--yes",
        ],
    )?;
    assert_eq!(rev_bad.status.code(), Some(1));
    let bad_sarif_json = parse_json(&fs::read(&bad_sarif)?)?;
    let bad_results = bad_sarif_json["runs"][0]["results"]
        .as_array()
        .ok_or("missing bad batch results")?;
    assert!(bad_results.iter().any(|r| {
        r["ruleId"] == "P2A-BATCH-READ-ERROR"
            && r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"]
                == "prod/broken.p2a.yaml"
    }));
    let val_bad = run_cli(bin, &["validate", "--dir", ws_str(&batch_dir)?, "--json"])?;
    assert_eq!(val_bad.status.code(), Some(1));
    let val_bad_json = parse_json(&val_bad.stdout)?;
    assert_eq!(val_bad_json["failed"], 1);
    assert_eq!(val_bad_json["passed"], 3);

    // 6. Symlink rejection inside --dir
    let _ = fs::remove_file(&bad_file);
    let sym_file = sub_dir.join("sym.p2a.yaml");
    #[cfg(unix)]
    let sym_ok = std::os::unix::fs::symlink(&doc_a, &sym_file).is_ok();
    #[cfg(windows)]
    let sym_ok = std::os::windows::fs::symlink_file(&doc_a, &sym_file).is_ok();
    if sym_ok {
        let sym_res = run_cli(bin, &["validate", "--dir", ws_str(&batch_dir)?, "--json"])?;
        assert_eq!(sym_res.status.code(), Some(2));
    }

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c2_4_error_format_json_covers_clap_and_runtime_and_redacts_secrets() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("c2_4")?;

    // 1. Runtime missing file (flag before AND after subcommand)
    let missing = ws.join("missing.p2a.yaml");
    let missing_s = ws_str(&missing)?;
    for args in [
        vec!["--error-format", "json", "validate", missing_s],
        vec!["validate", missing_s, "--error-format", "json"],
    ] {
        let out = run_cli(bin, &args)?;
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty(), "stdout must stay empty on error");
        let j = parse_json(&out.stderr)?;
        assert_eq!(j["schema_version"], 1);
        assert_eq!(j["exit_code"], 2);
        assert!(j["error_code"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(j["retryable"], false);
    }

    // 2. Raw Clap parse errors before & after subcommand + secret redaction
    let secret = "sk-proj-SecretTokenShouldNeverLeak123456";
    for args in [
        vec!["--error-format", "json", "validate", "--bogus-flag", secret],
        vec!["validate", "--bogus-flag", secret, "--error-format=json"],
    ] {
        let out = run_cli(bin, &args)?;
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let stderr_str = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr_str.contains(secret));
        let j = parse_json(&out.stderr)?;
        assert_eq!(j["schema_version"], 1);
        assert_eq!(j["exit_code"], 2);
        assert_eq!(j["error_code"], "CLI_USAGE");
    }

    // 3. Validation error (exit 1) keeps stderr as single parseable JSON object
    let invalid_yaml = ws.join("invalid.p2a.yaml");
    fs::write(&invalid_yaml, "bad: [yaml")?;
    let val_err = run_cli(
        bin,
        &["validate", ws_str(&invalid_yaml)?, "--error-format", "json"],
    )?;
    assert_eq!(val_err.status.code(), Some(1));
    assert!(val_err.stdout.is_empty());
    let vj = parse_json(&val_err.stderr)?;
    assert_eq!(vj["exit_code"], 1);
    assert_eq!(vj["error_code"], "VALIDATION_BLOCKED");

    // 4. Approval error (exit 4)
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let existing_out = ws.join("existing.svg");
    fs::write(&existing_out, b"<svg/>")?;
    let appr_err = run_cli(
        bin,
        &[
            "--error-format",
            "json",
            "render",
            ws_str(&golden)?,
            "--out",
            ws_str(&existing_out)?,
        ],
    )?;
    assert_eq!(appr_err.status.code(), Some(4));
    assert!(appr_err.stdout.is_empty());
    let aj = parse_json(&appr_err.stderr)?;
    assert_eq!(aj["exit_code"], 4);
    assert_eq!(aj["error_code"], "APPROVAL_REQUIRED");

    // 5. Async AI command error suppresses non-JSON stderr progress so stderr stays valid JSON
    let ai_err = run_cli(
        bin,
        &[
            "--workspace",
            ws_str(&ws)?,
            "--error-format",
            "json",
            "ask",
            ws_str(&golden)?,
            "Explain VPC",
            "--profile",
            "missing-profile",
        ],
    )?;
    assert_eq!(ai_err.status.code(), Some(2));
    assert!(ai_err.stdout.is_empty());
    let aij = parse_json(&ai_err.stderr)?;
    assert_eq!(aij["schema_version"], 1);
    assert_eq!(aij["exit_code"], 2);

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c2_5_doctor_companions_policy_and_mcp_config_presets_verify() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("c2_5")?;
    let fake_bin = ws.join("fake_bin");
    fs::create_dir_all(&fake_bin)?;

    #[cfg(windows)]
    let (mcp_name, srv_name) = ("prompt2aws-mcp.exe", "prompt2aws-server.exe");
    #[cfg(not(windows))]
    let (mcp_name, srv_name) = ("prompt2aws-mcp", "prompt2aws-server");

    let fake_mcp = fake_bin.join(mcp_name);
    let fake_srv = fake_bin.join(srv_name);
    // Sentinel files that must NEVER be executed
    fs::write(&fake_mcp, b"not-executed-mcp")?;
    fs::write(&fake_srv, b"not-executed-server")?;

    // 1. doctor --json: absent policy -> pass/configured=false, companions found-on-path, 0 subprocesses
    let doc_out = Command::new(bin)
        .env("PATH", &fake_bin)
        .args(["--workspace", ws_str(&ws)?, "doctor", "--json"])
        .stdin(Stdio::null())
        .output()?;
    assert!(doc_out.status.success());
    let dj = parse_json(&doc_out.stdout)?;
    assert_eq!(dj["subprocesses_executed"], 0);
    assert_eq!(dj["network_requests"], 0);
    assert_eq!(dj["checks"]["companions"]["subprocesses_executed"], 0);
    assert_eq!(dj["checks"]["companions"]["prompt2aws_mcp"]["found"], true);
    assert_eq!(
        dj["checks"]["companions"]["prompt2aws_server"]["found"],
        true
    );
    assert_eq!(dj["checks"]["mcp_policy"]["configured"], false);
    assert_eq!(dj["checks"]["mcp_policy"]["status"], "pass");

    // Valid .prompt2aws/mcp-policy.yaml -> configured=true, valid=true
    fs::create_dir_all(ws.join(".prompt2aws"))?;
    fs::write(
        ws.join(".prompt2aws").join("mcp-policy.yaml"),
        "schema_version: 1\ngovernance:\n  default_waivers_file: waivers.yaml\n",
    )?;
    let doc_pol = run_cli(bin, &["--workspace", ws_str(&ws)?, "doctor", "--json"])?;
    assert!(doc_pol.status.success());
    let dpj = parse_json(&doc_pol.stdout)?;
    assert_eq!(dpj["checks"]["mcp_policy"]["configured"], true);
    assert_eq!(dpj["checks"]["mcp_policy"]["valid"], true);
    assert_eq!(
        dpj["checks"]["mcp_policy"]["default_waivers_file"],
        "waivers.yaml"
    );

    // Malformed .prompt2aws/mcp-policy.yaml -> configured=true, valid=false, status=warn
    fs::write(
        ws.join(".prompt2aws").join("mcp-policy.yaml"),
        "schema_version: 99\n",
    )?;
    let doc_bad_pol = run_cli(bin, &["--workspace", ws_str(&ws)?, "doctor", "--json"])?;
    assert!(doc_bad_pol.status.success());
    let dbpj = parse_json(&doc_bad_pol.stdout)?;
    assert_eq!(dbpj["checks"]["mcp_policy"]["configured"], true);
    assert_eq!(dbpj["checks"]["mcp_policy"]["valid"], false);
    assert_eq!(dbpj["checks"]["mcp_policy"]["status"], "warn");
    let _ = fs::remove_file(ws.join(".prompt2aws").join("mcp-policy.yaml"));

    // 2. mcp-config vscode + claude-code + --profile + --toolsets + --binary-path + --verify
    let vs = run_cli(
        bin,
        &[
            "--workspace",
            ws_str(&ws)?,
            "mcp-config",
            "--client",
            "vscode",
            "--profile",
            "reviewer",
            "--toolsets",
            "eca,core",
        ],
    )?;
    assert!(vs.status.success());
    let vsj = parse_json(&vs.stdout)?;
    let vs_srv = &vsj["servers"]["prompt2aws"];
    assert_eq!(vs_srv["type"], "stdio");
    assert_eq!(vs_srv["command"], "prompt2aws-mcp");
    let vs_args: Vec<&str> = vs_srv["args"]
        .as_array()
        .ok_or("missing args")?
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(vs_args.windows(2).any(|w| w == ["--profile", "reviewer"]));
    assert!(vs_args.windows(2).any(|w| w == ["--toolsets", "eca,core"]));

    let cc = run_cli(
        bin,
        &[
            "--workspace",
            ws_str(&ws)?,
            "mcp-config",
            "--client",
            "claude-code",
        ],
    )?;
    assert!(cc.status.success());
    let ccj = parse_json(&cc.stdout)?;
    let cc_args = ccj["mcpServers"]["prompt2aws"]["args"]
        .as_array()
        .ok_or("missing claude-code args")?;
    assert!(cc_args
        .windows(2)
        .any(|w| w == ["reviewer", "nope"] || w == ["--profile", "architect"]));

    // --binary-path auto + --verify (zero subprocesses, filesystem_check_only)
    let verify_ok = Command::new(bin)
        .env("PATH", &fake_bin)
        .args([
            "--workspace",
            ws_str(&ws)?,
            "mcp-config",
            "--client",
            "vscode",
            "--binary-path",
            "auto",
            "--verify",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(
        verify_ok.status.success(),
        "verify failed: {}",
        String::from_utf8_lossy(&verify_ok.stderr)
    );
    let vok = parse_json(&verify_ok.stdout)?;
    assert_eq!(vok["verification_mode"], "filesystem_check_only");
    assert_eq!(vok["subprocesses_executed"], 0);
    assert_eq!(vok["ok"], true);
    assert_eq!(vok["checks"]["binary"]["status"], "found");

    // --verify with missing binary exits 1 cleanly
    let verify_bad = run_cli(
        bin,
        &[
            "--workspace",
            ws_str(&ws)?,
            "mcp-config",
            "--client",
            "vscode",
            "--binary-path",
            ws_str(&ws.join("nonexistent-mcp"))?,
            "--verify",
        ],
    )?;
    assert_eq!(verify_bad.status.code(), Some(1));
    let vbad = parse_json(&verify_bad.stdout)?;
    assert_eq!(vbad["verification_mode"], "filesystem_check_only");
    assert_eq!(vbad["ok"], false);

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

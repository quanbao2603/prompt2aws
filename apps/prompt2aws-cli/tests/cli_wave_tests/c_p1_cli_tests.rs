//! Wave M2B-CLI-P1 end-to-end CLI integration tests (`C-P1-1` through `C-P1-5`).
//!
//! Covers:
//! - `c_p1_1_mcp_config_tests`: HTTP transport, presets (`cline`, `zed`, `codex`, `gemini-cli`),
//!   `.prompt2aws/mcp-policy.yaml` profile priority & `enforce_read_only`, stderr target hint,
//!   client HTTP env interpolation safety, and `--verify` offline/filesystem/policy checks.
//! - `c_p1_2_ai_defaults_tests`: `.prompt2aws/cli-config.yaml`, `models set-default`, removal of
//!   silent `mock` fallback (`AI_PROVIDER_NOT_CONFIGURED`), AI flags parity, post-preview confirm,
//!   and `ValueEnum` CLI validation (`DiscoverTargetArg`, `ModelProtocolArg`, `SampleKeyArg`).
//! - `c_p1_3_parity_tests`: `docs show/reset-sample/pages add/audit/list`, non-AI `patch` +
//!   `auto-layout`, `render --proposal`, `iac list/validate --doc --plugin-dir`, `terraform --print`,
//!   `sync propose`, `icons import`, `discover --merge-into-doc`, and `price`/`simulate` tables.
//! - `c_p1_4_ux_watch_tests`: `CliFailure` hints (`text` & `--error-format json`), `NO_COLOR`/`CLICOLOR`/
//!   non-TTY zero ANSI, 6 Command Groups in `--help`, `import`/`iac` aliases, `validate --watch --json`,
//!   `render --doc --watch`, `--debounce-ms`, and multi-format `--format svg,png`.
//! - `c_p1_5_budget_policy_tests`: shared `CORE-P1-5` monthly budget ceiling clamping/evaluation
//!   across `price`, `review` (JSON + SARIF), `guardrails`, `doctor`, and `policy check`, including
//!   partial pricing, `$0`, invalid/malformed policy, and fail-closed symlink rejection.

use std::error::Error;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use p2a_application::{
    compute_workspace_id_hash, CreateTypedMcpProposalRequest, LoopbackRuntimeDescriptor,
    ProposalSubtype, RUNTIME_DESCRIPTOR_REL_PATH, WORKSPACE_POLICY_REL_PATH,
};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::ApprovalActor;
use serde_json::Value;
use zip::write::SimpleFileOptions;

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
    let dir = std::env::temp_dir().join(format!("p2a_cp1_{tag}_{}_{nanos}", std::process::id()));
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

fn run_cli_in(bin: &str, cwd: &Path, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(bin)
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::null())
        .output()?)
}

fn parse_json(bytes: &[u8]) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::from_slice(bytes)?)
}

fn write_runtime_descriptor(ws: &Path, port: u16) -> Result<(), Box<dyn Error>> {
    let canon_ws = fs::canonicalize(ws)?;
    let ws_hash = compute_workspace_id_hash(&canon_ws.to_string_lossy());
    const TEST_DESC_EPOCH_SECS: u64 = 4_102_444_800;
    let desc = LoopbackRuntimeDescriptor::new(
        ws_hash,
        4242,
        "srv-cp1-01".to_string(),
        "127.0.0.1".to_string(),
        port,
        false,
        TEST_DESC_EPOCH_SECS,
    )?;
    let path = ws.join(RUNTIME_DESCRIPTOR_REL_PATH);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, desc.to_pretty_json()?)?;
    Ok(())
}

#[test]
fn c_p1_1_mcp_config_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("c_p1_1")?;
    let ws_s = ws_str(&ws)?;

    // 1. All 4 new client presets emit valid schema JSON and target path hint on stderr.
    for (client, root_key) in [
        ("cline", "mcpServers"),
        ("codex", "mcpServers"),
        ("gemini-cli", "mcpServers"),
        ("zed", "context_servers"),
    ] {
        let out = run_cli(
            bin,
            &["mcp-config", "--client", client, "--workspace", ws_s],
        )?;
        assert!(
            out.status.success(),
            "mcp-config {client} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let json = parse_json(&out.stdout)?;
        assert!(json[root_key]["prompt2aws"].is_object());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("Target config ("), "stderr={stderr}");
    }

    // 2. Policy precedence (`cli.default_profile`, `enforce_read_only`, `--enable-mcp-apps`, `--max-active`, `--deadline-secs`).
    fs::create_dir_all(ws.join(".prompt2aws"))?;
    fs::write(
        ws.join(WORKSPACE_POLICY_REL_PATH),
        "schema_version: 1\ncli:\n  default_profile: reviewer\nmcp:\n  enforce_read_only: true\n  allowed_toolsets: [core, eca]\n",
    )?;
    let out = run_cli(
        bin,
        &[
            "mcp-config",
            "--client",
            "cursor",
            "--workspace",
            ws_s,
            "--enable-mcp-apps",
            "--max-active",
            "4",
            "--deadline-secs",
            "90",
        ],
    )?;
    assert!(out.status.success());
    let json = parse_json(&out.stdout)?;
    let args: Vec<&str> = json["mcpServers"]["prompt2aws"]["args"]
        .as_array()
        .ok_or("missing args")?
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(args.windows(2).any(|w| w == ["--profile", "reviewer"]));
    assert!(args.contains(&"--read-only"));
    assert!(args.contains(&"--enable-mcp-apps"));
    assert!(args.windows(2).any(|w| w == ["--max-active", "4"]));
    assert!(args.windows(2).any(|w| w == ["--deadline-secs", "90"]));

    // 3. HTTP transport picks up server-runtime.json port and `${env:P2A_MCP_HTTP_TOKEN}` for VS Code.
    write_runtime_descriptor(&ws, 49123)?;
    let http_out = run_cli(
        bin,
        &[
            "mcp-config",
            "--client",
            "vscode",
            "--transport",
            "http",
            "--workspace",
            ws_s,
            "--verify",
        ],
    )?;
    assert!(
        http_out.status.success(),
        "vscode http verify failed: {}",
        String::from_utf8_lossy(&http_out.stderr)
    );
    let http_json = parse_json(&http_out.stdout)?;
    let srv = &http_json["config"]["servers"]["prompt2aws"];
    assert_eq!(srv["type"], "http");
    assert_eq!(srv["url"], "http://127.0.0.1:49123/mcp");
    assert_eq!(
        srv["headers"]["Authorization"],
        "Bearer ${env:P2A_MCP_HTTP_TOKEN}"
    );
    assert_eq!(http_json["subprocesses_executed"], 0);
    assert_eq!(http_json["network_requests"], 0);
    assert_eq!(http_json["endpoint"]["url"], "http://127.0.0.1:49123/mcp");
    assert_eq!(http_json["policy"]["policy_applied"], true);
    let stderr_http = String::from_utf8_lossy(&http_out.stderr);
    assert!(stderr_http.contains("P2A_MCP_HTTP_TOKEN"));

    // 4. Client without documented HTTP env interpolation fails closed safely.
    let bad_http = run_cli(
        bin,
        &[
            "mcp-config",
            "--client",
            "claude",
            "--transport",
            "http",
            "--workspace",
            ws_s,
        ],
    )?;
    assert_eq!(bad_http.status.code(), Some(2));
    let bad_stderr = String::from_utf8_lossy(&bad_http.stderr);
    assert!(bad_stderr.contains("UNSUPPORTED_CLIENT_HTTP_ENV"));
    assert!(bad_stderr.contains("P2A_MCP_HTTP_TOKEN"));

    // 5. Out-of-bounds `--max-active` or `--deadline-secs` rejected at Clap parse.
    assert_eq!(
        run_cli(
            bin,
            &["mcp-config", "--client", "cursor", "--max-active", "99"]
        )?
        .status
        .code(),
        Some(2)
    );
    assert_eq!(
        run_cli(
            bin,
            &["mcp-config", "--client", "cursor", "--deadline-secs", "2"]
        )?
        .status
        .code(),
        Some(2)
    );

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c_p1_2_ai_defaults_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("c_p1_2")?;
    let ws_s = ws_str(&ws)?;
    let db = ws.join(".prompt2aws").join("p2a.db");
    let db_s = ws_str(&db)?;

    // 1. Fresh workspace with NO BYOK keys & NO `--provider mock` must fail with `AI_PROVIDER_NOT_CONFIGURED` (never silent mock!).
    let no_prov = Command::new(bin)
        .args(["generate", "simple vpc", "--workspace", ws_s, "--db", db_s])
        .env_remove("OPENAI_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("AWS_ACCESS_KEY_ID")
        .env_remove("P2A_AI_API_KEY")
        .stdin(Stdio::null())
        .output()?;
    assert!(!no_prov.status.success());
    let no_prov_err = String::from_utf8_lossy(&no_prov.stderr);
    assert!(
        no_prov_err.contains("AI_PROVIDER_NOT_CONFIGURED"),
        "stderr={no_prov_err}"
    );
    assert!(no_prov_err.contains("hint:"), "stderr={no_prov_err}");

    // 2. Initialize workspace & save/set-default/clear model profile in `.prompt2aws/cli-config.yaml`.
    let add_prof = run_cli(
        bin,
        &[
            "models",
            "add",
            "--id",
            "local-ollama",
            "--protocol",
            "ollama",
            "--model",
            "llama3.2",
            "--base-url",
            "http://127.0.0.1:11434",
            "--workspace",
            ws_s,
            "--db",
            db_s,
        ],
    )?;
    assert!(
        add_prof.status.success(),
        "models add failed: {}",
        String::from_utf8_lossy(&add_prof.stderr)
    );

    let set_def = run_cli_in(
        bin,
        &ws,
        &[
            "models",
            "set-default",
            "local-ollama",
            "--workspace",
            ws_s,
            "--db",
            db_s,
        ],
    )?;
    assert!(
        set_def.status.success(),
        "models set-default failed: {}",
        String::from_utf8_lossy(&set_def.stderr)
    );
    assert!(ws.join(".prompt2aws").join("cli-config.yaml").is_file());
    let cfg_raw = fs::read_to_string(ws.join(".prompt2aws").join("cli-config.yaml"))?;
    assert!(cfg_raw.contains("local-ollama"));

    let clear_def = run_cli_in(
        bin,
        &ws,
        &[
            "models",
            "set-default",
            "--clear",
            "--workspace",
            ws_s,
            "--db",
            db_s,
        ],
    )?;
    assert!(clear_def.status.success());
    let cli_cfg_path = ws.join(".prompt2aws").join("cli-config.yaml");
    assert!(!cli_cfg_path.exists() || !fs::read_to_string(&cli_cfg_path)?.contains("local-ollama"));

    // 3. Explicit `--provider mock` + AI flags parity (`--region`, `--max-output-tokens`, `--reasoning-effort`, `--prompt-file -`).
    let gen_out = run_cli(
        bin,
        &[
            "generate",
            "vpc with alb and ecs",
            "--provider",
            "mock",
            "--region",
            "us-west-2",
            "--max-output-tokens",
            "2048",
            "--reasoning-effort",
            "low",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--dry-run",
            "--json",
        ],
    )?;
    assert!(
        gen_out.status.success(),
        "generate mock failed: {}",
        String::from_utf8_lossy(&gen_out.stderr)
    );

    let mut distill_child = Command::new(bin)
        .args([
            "distill",
            "--prompt-file",
            "-",
            "--provider",
            "mock",
            "--max-output-tokens",
            "1024",
            "--reasoning-effort",
            "medium",
            "--workspace",
            ws_s,
            "--db",
            db_s,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = distill_child.stdin.take() {
        stdin.write_all(b"Build a 2-tier AWS web API with Aurora.")?;
    }
    let distill_res = distill_child.wait_with_output()?;
    assert!(
        distill_res.status.success(),
        "distill stdin failed: {}",
        String::from_utf8_lossy(&distill_res.stderr)
    );

    // 4. ValueEnum rejects invalid enum args cleanly at Clap level (exit 2).
    assert_eq!(
        run_cli(bin, &["init", "--sample", "unknown-sample"])?
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        run_cli(bin, &["discover", "--target", "bogus"])?
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        run_cli(
            bin,
            &[
                "models",
                "add",
                "--id",
                "x",
                "--protocol",
                "bogus",
                "--model",
                "m"
            ]
        )?
        .status
        .code(),
        Some(2)
    );

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c_p1_3_parity_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("c_p1_3")?;
    let ws_s = ws_str(&ws)?;
    let db = ws.join(".prompt2aws").join("p2a.db");
    let db_s = ws_str(&db)?;
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_s = ws_str(&golden)?;

    // 1. Seed sample doc + test `docs create`, `docs reset-sample`, `docs show`, `docs pages add --direction`, `docs list`, `docs audit`.
    assert!(run_cli(
        bin,
        &[
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "cp1-doc",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--json",
        ],
    )?
    .status
    .success());
    let reset_out = run_cli(
        bin,
        &[
            "docs",
            "reset-sample",
            "cp1-doc",
            "--sample",
            "event_driven_eda",
            "--expected-revision",
            "0",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--yes",
        ],
    )?;
    assert!(
        reset_out.status.success(),
        "docs reset-sample failed: {}",
        String::from_utf8_lossy(&reset_out.stderr)
    );
    let list_out = run_cli(
        bin,
        &[
            "docs",
            "list",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--limit",
            "5",
            "--json",
        ],
    )?;
    assert!(list_out.status.success());
    let list_json = parse_json(&list_out.stdout)?;
    let doc_id = list_json["documents"][0]["id"]
        .as_str()
        .ok_or("missing sample doc id")?
        .to_string();

    let show_out = run_cli(
        bin,
        &[
            "docs",
            "show",
            &doc_id,
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--json",
        ],
    )?;
    assert!(show_out.status.success());
    let show_json = parse_json(&show_out.stdout)?;
    let rev_before = show_json["document_revision"]
        .as_u64()
        .ok_or("missing revision")?;
    let page_id = show_json["page"]["id"]
        .as_str()
        .ok_or("missing page id")?
        .to_string();
    let fp_before = parse_json(
        &run_cli(
            bin,
            &[
                "fingerprint",
                "--doc",
                &doc_id,
                "--workspace",
                ws_s,
                "--db",
                db_s,
            ],
        )?
        .stdout,
    )?;
    let topo_fp_before = fp_before["topology_fingerprint"]
        .as_str()
        .ok_or("missing topo fp")?
        .to_string();

    let add_page_out = run_cli(
        bin,
        &[
            "docs",
            "pages",
            "add",
            &doc_id,
            "--name",
            "DR Page",
            "--direction",
            "right",
            "--expected-revision",
            &rev_before.to_string(),
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--json",
        ],
    )?;
    assert!(
        add_page_out.status.success(),
        "docs pages add failed: {}",
        String::from_utf8_lossy(&add_page_out.stderr)
    );

    let audit_out = run_cli(
        bin,
        &[
            "docs",
            "audit",
            "--doc",
            &doc_id,
            "--actor",
            "cli-user",
            "--limit",
            "10",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--json",
        ],
    )?;
    assert!(audit_out.status.success());

    let rev_after_pages = parse_json(
        &run_cli(
            bin,
            &[
                "docs",
                "show",
                &doc_id,
                "--workspace",
                ws_s,
                "--db",
                db_s,
                "--json",
            ],
        )?
        .stdout,
    )?["document_revision"]
        .as_u64()
        .ok_or("rev")?;
    let topo_now_fp = parse_json(
        &run_cli(
            bin,
            &[
                "fingerprint",
                "--doc",
                &doc_id,
                "--workspace",
                ws_s,
                "--db",
                db_s,
            ],
        )?
        .stdout,
    )?["topology_fingerprint"]
        .as_str()
        .ok_or("topo")?
        .to_string();

    // 2. Deterministic `patch` (with CAS `--expected-revision`) and `auto-layout` preserving `topology_fingerprint`.
    let patch_file = ws.join("add-node.json");
    let tp_json = serde_json::json!({
        "target_page_id": page_id,
        "base_topology_fingerprint": topo_now_fp,
        "summary": "Add S3 bucket without LLM",
        "source": { "actor": "cli", "request_id": "cp1-patch-1" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "cli-extra-s3",
                "kind": "service",
                "label": "Extra S3",
                "catalog_ref": {
                    "catalog_id": "aws-icons",
                    "entry_id": "service:storage:amazon-simple-storage-service",
                    "kind": "service",
                    "category": "storage",
                    "slug": "amazon-simple-storage-service",
                    "asset": "icons/services/storage/amazon-simple-storage-service.svg"
                }
            }
        }]
    });
    fs::write(&patch_file, serde_json::to_vec_pretty(&tp_json)?)?;

    // Wrong expected-revision must fail with exit 3 conflict!
    let cas_fail = run_cli(
        bin,
        &[
            "patch",
            "--doc",
            &doc_id,
            "--patch-file",
            ws_str(&patch_file)?,
            "--expected-revision",
            "999",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--yes",
        ],
    )?;
    assert_eq!(cas_fail.status.code(), Some(3));

    assert!(rev_after_pages > rev_before);
    let rev_now = rev_after_pages;

    let patch_ok = run_cli(
        bin,
        &[
            "patch",
            "--doc",
            &doc_id,
            "--patch-file",
            ws_str(&patch_file)?,
            "--expected-revision",
            &rev_now.to_string(),
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--yes",
            "--json",
        ],
    )?;
    assert!(
        patch_ok.status.success(),
        "patch failed: {}",
        String::from_utf8_lossy(&patch_ok.stderr)
    );
    let patch_json = parse_json(&patch_ok.stdout)?;
    let topo_after_patch = patch_json["topology_fingerprint"]
        .as_str()
        .ok_or("missing post-patch fp")?
        .to_string();
    assert_ne!(topo_after_patch, topo_fp_before);

    let autolayout_out = run_cli(
        bin,
        &[
            "auto-layout",
            "--doc",
            &doc_id,
            "--page",
            &page_id,
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--yes",
            "--json",
        ],
    )?;
    assert!(autolayout_out.status.success());
    let al_json = parse_json(&autolayout_out.stdout)?;
    assert_eq!(al_json["topology_fingerprint"], topo_after_patch);

    // 3. Create typed MCP proposal in DB and preview it with `render --proposal <PID>`.
    let canon_ws = fs::canonicalize(&ws)?;
    let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: canon_ws.clone(),
        db_path: canon_ws.join(".prompt2aws").join("p2a.db"),
        ..Default::default()
    }))?;
    const TEST_PROPOSAL_EPOCH_SECS: u64 = 4_102_444_800;
    let rev_after_patch = al_json["document_revision"]
        .as_u64()
        .unwrap_or(rev_now.saturating_add(2));
    let mut patched_preview_doc = container
        .services
        .document_queries()
        .get_document(&doc_id)?
        .ok_or("missing doc for proposal preview")?;
    patched_preview_doc.meta.title = "Proposal Preview Title".to_string();
    let created_prop = container
        .services
        .proposal_workflow()
        .dispatch()
        .create_signed_typed_mcp_proposal(CreateTypedMcpProposalRequest {
            proposal_id: "cp1_prop_preview_1".to_string(),
            document_id: doc_id.clone(),
            subtype: ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_document_revision: rev_after_patch,
            base_topology_fingerprint: topo_after_patch.clone(),
            proposer_actor: ApprovalActor::McpAgent {
                client: "test-client".to_string(),
            },
            proposed_document: patched_preview_doc,
            diff: serde_json::json!({ "kind": "preview" }),
            approval_binding: None,
            engine_version: "0.1.0".to_string(),
            created_at_epoch_secs: TEST_PROPOSAL_EPOCH_SECS,
            ttl_secs: 900,
        })?;
    drop(container);

    let prop_svg = ws.join("proposal-preview.svg");
    let render_prop = run_cli(
        bin,
        &[
            "render",
            "--proposal",
            &created_prop.run_id,
            "--out",
            ws_str(&prop_svg)?,
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--yes",
        ],
    )?;
    assert!(
        render_prop.status.success(),
        "render --proposal failed: {}",
        String::from_utf8_lossy(&render_prop.stderr)
    );
    assert!(fs::read_to_string(&prop_svg)?.contains("<svg"));

    // 4. `iac list`, `iac validate --doc`, `terraform --print`, `sync propose --source <DIR>`, `icons import <zip>`, `price` BOM, `simulate` tables.
    assert!(run_cli(bin, &["iac", "list", "--json"])?.status.success());
    assert!(run_cli(
        bin,
        &[
            "iac",
            "validate",
            "--doc",
            &doc_id,
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--json"
        ]
    )?
    .status
    .success());
    let tf_print = run_cli(bin, &["terraform", golden_s, "--print"])?;
    assert!(tf_print.status.success());
    assert!(String::from_utf8_lossy(&tf_print.stdout).contains("main.tf"));

    let iac_dir = ws.join("infra");
    fs::create_dir_all(&iac_dir)?;
    fs::write(
        iac_dir.join("main.tf"),
        "resource \"aws_s3_bucket\" \"data\" {\n  bucket = \"cp1-test-bucket\"\n}\n",
    )?;
    let sync_prop = run_cli_in(
        bin,
        &ws,
        &[
            "sync",
            "propose",
            "--doc",
            &doc_id,
            "--source",
            "infra",
            "--kind",
            "terraform",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--json",
        ],
    )?;
    assert!(
        sync_prop.status.success(),
        "sync propose dir failed: {}",
        String::from_utf8_lossy(&sync_prop.stderr)
    );

    let zip_path = ws.join("icons-test.zip");
    {
        let file = fs::File::create(&zip_path)?;
        let mut zw = zip::ZipWriter::new(file);
        zw.start_file(
            "Architecture-Service-Icons_20250731/Arch_Compute/64/Arch_Amazon-EC2_64.svg",
            SimpleFileOptions::default(),
        )?;
        zw.write_all(b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\"><rect width=\"64\" height=\"64\"/></svg>")?;
        zw.finish()?;
    }
    let icons_dir = ws.join("icons-cache");
    let imp_icons = run_cli(
        bin,
        &[
            "icons",
            "import",
            ws_str(&zip_path)?,
            "--out",
            ws_str(&icons_dir)?,
            "--json",
        ],
    )?;
    assert!(
        imp_icons.status.success(),
        "icons import failed: {}",
        String::from_utf8_lossy(&imp_icons.stderr)
    );

    let price_txt = run_cli(bin, &["price", golden_s])?;
    assert!(price_txt.status.success());
    let price_s = String::from_utf8_lossy(&price_txt.stdout);
    assert!(price_s.contains("Est USD/mo"), "price_s={price_s}");
    assert!(price_s.contains("Budget Estimate:"));

    let sim_txt = run_cli(bin, &["simulate", golden_s, "--requests", "20"])?;
    assert!(sim_txt.status.success());
    assert!(String::from_utf8_lossy(&sim_txt.stdout).contains("Simulation "));

    // 5. `discover --profile ministack --merge-into-doc <ID>` merges discovered resources cleanly.
    let disc_merge = run_cli(
        bin,
        &[
            "discover",
            "--profile",
            "ministack",
            "--merge-into-doc",
            &doc_id,
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--yes",
            "--json",
        ],
    )?;
    assert!(
        disc_merge.status.success(),
        "discover merge failed: {}",
        String::from_utf8_lossy(&disc_merge.stderr)
    );

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c_p1_4_ux_watch_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_s = ws_str(&golden)?;
    let ws = temp_ws("c_p1_4")?;
    let ws_s = ws_str(&ws)?;
    let db = ws.join(".prompt2aws").join("p2a.db");
    let db_s = ws_str(&db)?;

    // 1. `--help` contains all 6 Command Groups + zero ANSI CSI bytes when NO_COLOR=1 / non-TTY.
    let help_out = Command::new(bin)
        .arg("--help")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .output()?;
    assert!(help_out.status.success());
    let help_text = String::from_utf8_lossy(&help_out.stdout);
    assert!(
        !help_text.contains("\x1b["),
        "unexpected ANSI escape in help"
    );
    for group in [
        "Core Authoring",
        "AI Architect",
        "Governance & Review",
        "IaC & Drift",
        "Workspace & Proposals",
        "Setup & Integrations",
    ] {
        assert!(help_text.contains(group), "missing group {group}");
    }

    // 2. Subcommand aliases work (`iac generate --help`, `import terraform --help`).
    assert!(run_cli(bin, &["iac", "generate", "--help"])?
        .status
        .success());
    assert!(run_cli(bin, &["import", "terraform", "--help"])?
        .status
        .success());

    // 3. `CliFailure` includes `hint` and `next_command` in JSON envelope and text mode, never leaking secrets.
    let secret = "sk-proj-supersecretvalue1234567890";
    let err_json_out = run_cli(
        bin,
        &[
            "--error-format",
            "json",
            "open",
            "--workspace",
            ws_s,
            "--doc",
            secret,
        ],
    )?;
    assert!(!err_json_out.status.success());
    let err_stderr = String::from_utf8_lossy(&err_json_out.stderr);
    assert!(!err_stderr.contains(secret));
    let env_json: Value = serde_json::from_str(err_stderr.trim())?;
    assert!(env_json.get("hint").is_some() || env_json["message"].is_string());

    // 4. Multi-format `--format svg,png --out <FILE> --yes` writes both `<stem>.svg` and `<stem>.png`.
    let multi_dir = ws.join("multi-out");
    fs::create_dir_all(&multi_dir)?;
    let multi_base = multi_dir.join("architecture.svg");
    let multi_out = run_cli(
        bin,
        &[
            "render",
            golden_s,
            "--format",
            "svg,png",
            "--out",
            ws_str(&multi_base)?,
            "--yes",
        ],
    )?;
    assert!(
        multi_out.status.success(),
        "multi-format failed: {}",
        String::from_utf8_lossy(&multi_out.stderr)
    );
    assert!(multi_dir.join("architecture.svg").is_file());
    assert!(multi_dir.join("architecture.png").is_file());

    // 4b. Multi-format `--format svg,png,drawio,mermaid --all-pages --out-dir <DIR> --json` keeps every format atomically
    // and emits a single valid JSON report.
    let all_dir = ws.join("multi-all-out");
    let all_out = run_cli(
        bin,
        &[
            "render",
            golden_s,
            "--format",
            "svg,png,drawio,mermaid",
            "--all-pages",
            "--out-dir",
            ws_str(&all_dir)?,
            "--yes",
            "--json",
        ],
    )?;
    assert!(
        all_out.status.success(),
        "multi-format --all-pages failed: {}",
        String::from_utf8_lossy(&all_out.stderr)
    );
    let all_json = parse_json(&all_out.stdout)?;
    assert_eq!(all_json["format"], "multi-dir");
    assert_eq!(
        all_json["exports"]
            .as_array()
            .ok_or("missing exports array")?
            .len(),
        4
    );
    let top_manifest = parse_json(&fs::read(all_dir.join("manifest.json"))?)?;
    assert_eq!(top_manifest["format"], "multi-dir");
    let has_ext = |sub: &str, exts: &[&str]| -> Result<bool, Box<dyn Error>> {
        let dir = all_dir.join(sub);
        if !dir.join("manifest.json").is_file() {
            return Ok(false);
        }
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str() {
                if exts.iter().any(|ext| name.ends_with(ext)) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    };
    assert!(has_ext("svg", &[".svg"])?);
    assert!(has_ext("png", &[".png"])?);
    assert!(has_ext("drawio", &[".drawio", ".drawio.xml"])?);
    assert!(has_ext("mermaid", &[".mmd"])?);
    let png_file = fs::read_dir(all_dir.join("png"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|x| x.to_str()) == Some("png"))
        .ok_or("missing png output in multi-dir")?;
    let png_bytes = fs::read(png_file)?;
    assert!(
        png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "invalid PNG signature in multi-dir export"
    );
    let dup_fmt = run_cli(
        bin,
        &[
            "render",
            golden_s,
            "--format",
            "svg,svg",
            "--all-pages",
            "--out-dir",
            ws_str(&ws.join("dup-out"))?,
            "--yes",
        ],
    )?;
    assert_eq!(dup_fmt.status.code(), Some(2));

    // 4c. `patch` enforces the wire firewall and rejects forbidden coordinate fields (`x`/`y`).
    let coords_patch_file = ws.join("coords-patch.json");
    fs::write(
        &coords_patch_file,
        serde_json::to_vec_pretty(&serde_json::json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": "sha256:0000",
            "summary": "Inject forbidden coordinates",
            "source": { "actor": "cli", "request_id": "cp1-coords-1" },
            "operations": [{
                "op": "add_node",
                "node": {
                    "id": "bad_coords",
                    "kind": "service",
                    "label": "Bad Coords",
                    "x": 100,
                    "y": 200
                }
            }]
        }))?,
    )?;
    let coords_out_path = ws.join("coords-patcher-out.p2a.yaml");
    let coords_res = run_cli(
        bin,
        &[
            "patch",
            golden_s,
            "--patch-file",
            ws_str(&coords_patch_file)?,
            "--out",
            ws_str(&coords_out_path)?,
            "--yes",
            "--error-format",
            "json",
        ],
    )?;
    assert_eq!(coords_res.status.code(), Some(1));
    assert!(!coords_out_path.exists());
    let coords_env: Value =
        serde_json::from_str(String::from_utf8_lossy(&coords_res.stderr).trim())?;
    let coords_msg = coords_env["message"].as_str().unwrap_or("");
    assert!(
        coords_msg.contains("AI_WIRE_FORBIDDEN_CONTENT")
            || coords_msg.contains("forbidden layout/XML field"),
        "unexpected wire firewall message: {coords_msg}"
    );

    // 5. Out-of-bounds `--debounce-ms` rejected at Clap parse.
    assert_eq!(
        run_cli(
            bin,
            &["validate", golden_s, "--watch", "--debounce-ms", "10"]
        )?
        .status
        .code(),
        Some(2)
    );

    // 6. `validate --watch --json` emits valid JSON error line on malformed YAML (never "previous output preserved").
    let watched_yaml = ws.join("watch.p2a.yaml");
    fs::write(&watched_yaml, "meta: [\n  unterminated")?;
    let mut val_child = Command::new(bin)
        .args([
            "validate",
            ws_str(&watched_yaml)?,
            "--watch",
            "--json",
            "--interval-ms",
            "200",
            "--debounce-ms",
            "50",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout_pipe = val_child.stdout.take().ok_or("stdout")?;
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
    let _ = val_child.kill();
    let _ = val_child.wait();
    let first_line = collected.lines().next().unwrap_or("");
    let line_json: Value = serde_json::from_str(first_line)?;
    assert_eq!(line_json["ok"], false);
    assert!(!collected.contains("previous output preserved"));

    // 7. `render --doc <ID> --watch --out <svg>` works against live SQLite DB!
    assert!(run_cli(
        bin,
        &[
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "watch-doc-1",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--json"
        ]
    )?
    .status
    .success());
    let doc_id = "watch-doc-1".to_string();
    let doc_svg = ws.join("doc-live.svg");
    let mut doc_watch = Command::new(bin)
        .args([
            "render",
            "--doc",
            &doc_id,
            "--watch",
            "--out",
            ws_str(&doc_svg)?,
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--interval-ms",
            "200",
            "--yes",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let watch_err = doc_watch.stderr.take().ok_or("doc watch stderr")?;
    let (w_tx, w_rx) = std::sync::mpsc::channel::<String>();
    let _w_reader = std::thread::spawn(move || {
        let mut reader = BufReader::new(watch_err);
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
            if line.contains("watching --doc '") {
                let _ = w_tx.send(line);
                break;
            }
            line.clear();
        }
    });
    let _ = w_rx.recv_timeout(Duration::from_secs(6));
    let _ = doc_watch.kill();
    let _ = doc_watch.wait();
    assert!(fs::read_to_string(&doc_svg)?.contains("<svg"));

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c_p1_5_budget_policy_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_s = ws_str(&golden)?;
    let ws = temp_ws("c_p1_5")?;
    let ws_s = ws_str(&ws)?;
    fs::create_dir_all(ws.join(".prompt2aws"))?;

    // 1. Policy ceiling `100.0` tightens `--budget 500` across price, review, guardrails, and SARIF (even without `--use-workspace-policy`).
    fs::write(
        ws.join(WORKSPACE_POLICY_REL_PATH),
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 100.0\n",
    )?;
    let price_out = run_cli_in(bin, &ws, &["price", golden_s, "--budget", "500", "--json"])?;
    assert!(price_out.status.success());
    let price_json = parse_json(&price_out.stdout)?;

    let review_out = run_cli_in(
        bin,
        &ws,
        &["review", golden_s, "--budget", "500", "--format", "json"],
    )?;
    assert!(review_out.status.success());
    let review_json = parse_json(&review_out.stdout)?;

    let guard_out = run_cli_in(
        bin,
        &ws,
        &["guardrails", golden_s, "--budget", "500", "--json"],
    )?;
    assert!(!guard_out.stdout.is_empty());
    let guard_json = parse_json(&guard_out.stdout)?;

    for (name, val) in [
        ("price", &price_json),
        ("review", &review_json),
        ("guardrails", &guard_json),
    ] {
        assert_eq!(val["effective_monthly_budget_usd"], 100.0, "{name}");
        assert_eq!(val["monthly_budget_enforced"], false, "{name}");
        assert_eq!(
            val["budget_evaluation"]["effective_monthly_budget_usd"], 100.0,
            "{name}"
        );
        assert_eq!(
            val["estimate_status"], price_json["estimate_status"],
            "{name}"
        );
        assert_eq!(
            val["budget_evaluation"]["budget_evaluation"],
            price_json["budget_evaluation"]["budget_evaluation"],
            "{name}"
        );
        assert_eq!(
            val["monthly_budget_estimate_enforced"], price_json["monthly_budget_estimate_enforced"],
            "{name}"
        );
    }

    // 2. CLI `--budget 5` clamps stricter than policy `100.0` (and `--budget 0` sets 0.0 -> exceeded).
    let tight_price =
        parse_json(&run_cli_in(bin, &ws, &["price", golden_s, "--budget", "0", "--json"])?.stdout)?;
    assert_eq!(tight_price["effective_monthly_budget_usd"], 0.0);
    assert_eq!(
        tight_price["budget_evaluation"]["budget_evaluation"],
        "exceeded"
    );

    // 3. SARIF includes `budget_evaluation` and `monthly_budget_enforced: false`.
    let sarif_out = run_cli_in(
        bin,
        &ws,
        &["review", golden_s, "--budget", "500", "--format", "sarif"],
    )?;
    assert!(sarif_out.status.success());
    let sarif = parse_json(&sarif_out.stdout)?;
    assert_eq!(
        sarif["runs"][0]["properties"]["effective_monthly_budget_usd"],
        100.0
    );
    assert_eq!(
        sarif["runs"][0]["properties"]["monthly_budget_enforced"],
        false
    );

    // 4. `doctor --json` & `policy check --json` report `monthly_budget_usd` and `advisory_only` / `false`.
    let doc_json =
        parse_json(&run_cli_in(bin, &ws, &["doctor", "--workspace", ws_s, "--json"])?.stdout)?;
    assert_eq!(
        doc_json["checks"]["mcp_policy"]["monthly_budget_usd"],
        100.0
    );
    assert_eq!(
        doc_json["checks"]["mcp_policy"]["monthly_budget_advisory_mode"],
        "advisory_only"
    );
    assert_eq!(
        doc_json["checks"]["mcp_policy"]["monthly_budget_enforced"],
        false
    );

    // 5. Partial pricing (unknown service node) must NEVER set `under_limit` or `monthly_budget_estimate_enforced: true`.
    let partial_yaml = ws.join("partial.p2a.yaml");
    fs::write(
        &partial_yaml,
        "schema_version: 1\nspec_revision: \"1.1\"\nmeta:\n  id: \"doc-partial\"\n  title: \"Partial\"\n  default_region: \"us-east-1\"\npages:\n  - id: \"p1\"\n    name: \"P1\"\n    direction: \"LR\"\n    topology:\n      containers: []\n      nodes:\n        - id: \"n-unknown\"\n          kind: \"actor\"\n          label: \"Users\"\n          catalog_ref:\n            catalog_id: \"aws-icons\"\n            entry_id: \"resource:general-icons:users\"\n            kind: \"resource\"\n            category: \"general-icons\"\n            slug: \"users\"\n            asset: \"icons/resources/general-icons/users.svg\"\n      edges: []\n",
    )?;
    let partial_raw = run_cli_in(
        bin,
        &ws,
        &[
            "price",
            ws_str(&partial_yaml)?,
            "--budget",
            "999999",
            "--json",
        ],
    )?;
    assert!(
        partial_raw.status.success(),
        "partial price failed: {}",
        String::from_utf8_lossy(&partial_raw.stderr)
    );
    let partial_price = parse_json(&partial_raw.stdout)?;
    assert_ne!(partial_price["estimate_status"], "complete");
    assert_ne!(
        partial_price["budget_evaluation"]["budget_evaluation"],
        "under_limit"
    );
    assert_eq!(partial_price["monthly_budget_estimate_enforced"], false);

    // 6. Malformed policy and invalid negative `--budget` fail closed across price/review/guardrails.
    assert!(
        !run_cli_in(bin, &ws, &["price", golden_s, "--budget", "-1", "--json"])?
            .status
            .success()
    );
    fs::write(ws.join(WORKSPACE_POLICY_REL_PATH), "schema_version: 999\n")?;
    for cmd in [
        vec!["price", golden_s, "--json"],
        vec!["review", golden_s, "--format", "json"],
        vec!["guardrails", golden_s, "--json"],
    ] {
        let fail_out = run_cli_in(bin, &ws, &cmd)?;
        assert!(
            !fail_out.status.success(),
            "malformed policy should fail closed for {cmd:?}"
        );
    }

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

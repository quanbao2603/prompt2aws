//! Wave CM-1 end-to-end CLI integration tests (`C1-1` through `C1-5`).
//!
//! Covers:
//! - `C1-1`: `generate --title` & `--json`, `ask --max-output-tokens` (`512..=16384`),
//!   `models add` reasoning/token options, `models list` text/JSON fields, and
//!   partial `models update` with `--clear-*` resets & TTY/`--yes` confirmation on `--clear-api-key`.
//! - `C1-2`: zero-DB `distill`, redaction, `distill | generate --prompt-file -` Markdown pipe,
//!   rejection of `distill --json` pipe, and guarded atomic `distill --out`.
//! - `C1-3`: `docs history|undo|redo` (`expected_revision` CAS, non-TTY exit `4`, empty stack exit `1`),
//!   `docs pages list` `annotations` count, `proposals show --section annotations`, and `render --format drawio-xml`.
//! - `C1-4`: bounded YAML/JSON `--waivers`, SARIF `informationUri` + `suppressions` + `active_waiver_id`,
//!   expired waiver warnings & `--fail-on-expired-waivers`, and symlink/malformed waiver rejection.
//! - `C1-5`: `doctor --json` schema version `8` parity via `CURRENT_DB_MIGRATION_VERSION`.

use std::error::Error;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use p2a_application::{CreateTypedMcpProposalRequest, ProposalSubtype};
use p2a_infrastructure::{
    AppContainer, AppContainerConfig, P2aConfig, CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::ApprovalActor;
use p2a_schema::{fingerprint_topology, parse_yaml, Annotation, AnnotationKind};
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
    let dir = std::env::temp_dir().join(format!("p2a_cm1_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn now_secs() -> Result<u64, Box<dyn Error>> {
    Ok(4_102_444_800)
}

fn run_cli(bin: &str, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(bin).args(args).stdin(Stdio::null()).output()?)
}

fn run_cli_stdin(bin: &str, args: &[&str], stdin_bytes: &[u8]) -> Result<Output, Box<dyn Error>> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(stdin_bytes)?;
    }
    Ok(child.wait_with_output()?)
}

fn parse_json(bytes: &[u8]) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::from_slice(bytes)?)
}

fn ws_str(path: &Path) -> Result<&str, Box<dyn Error>> {
    Ok(path
        .to_str()
        .ok_or("workspace path contains invalid UTF-8")?)
}

#[test]
fn c1_1_ai_controls_and_model_profiles() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("c1_1")?;
    let ws_s = ws_str(&ws)?;
    let golden_s = ws_str(&golden)?;

    // 1. `generate --title ... --json` & `--json-report` default title
    let gen_titled = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "generate",
            "Build API",
            "--title",
            "Wave C1 Title",
            "--provider",
            "mock",
            "--dry-run",
            "--json",
        ],
    )?;
    assert!(
        gen_titled.status.success(),
        "generate --title --json failed: {}",
        String::from_utf8_lossy(&gen_titled.stderr)
    );
    let gen_json = parse_json(&gen_titled.stdout)?;
    assert_eq!(
        gen_json["proposed_document"]["meta"]["title"],
        "Wave C1 Title"
    );

    let gen_default = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "generate",
            "Build API",
            "--provider",
            "mock",
            "--dry-run",
            "--json-report",
        ],
    )?;
    assert!(gen_default.status.success());
    let gen_default_json = parse_json(&gen_default.stdout)?;
    assert_eq!(
        gen_default_json["proposed_document"]["meta"]["title"],
        "Generated AWS Architecture"
    );

    // 2. `ask --max-output-tokens` validation (`512..=16384`)
    let ask_low = run_cli(
        bin,
        &[
            "ask",
            golden_s,
            "Explain",
            "--max-output-tokens",
            "100",
            "--provider",
            "mock",
        ],
    )?;
    assert_eq!(ask_low.status.code(), Some(2));

    let ask_high = run_cli(
        bin,
        &[
            "ask",
            golden_s,
            "Explain",
            "--max-output-tokens",
            "20000",
            "--provider",
            "mock",
        ],
    )?;
    assert_eq!(ask_high.status.code(), Some(2));

    let ask_ok = run_cli(
        bin,
        &[
            "ask",
            golden_s,
            "Explain",
            "--max-output-tokens",
            "4096",
            "--provider",
            "mock",
            "--json",
        ],
    )?;
    assert!(
        ask_ok.status.success(),
        "ask failed: {}",
        String::from_utf8_lossy(&ask_ok.stderr)
    );
    let ask_json = parse_json(&ask_ok.stdout)?;
    assert!(ask_json["answer_markdown"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));

    // 3. `models add` bounds, `--reasoning-effort`, `--max-output-tokens`, and `--api-key` rejection
    let bad_tok_add = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "add",
            "--id",
            "prof1",
            "--protocol",
            "openai_compatible",
            "--model",
            "gpt-4o-mini",
            "--max-output-tokens",
            "100",
        ],
    )?;
    assert_eq!(bad_tok_add.status.code(), Some(2));

    let bad_key_flag = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "add",
            "--protocol",
            "openai",
            "--model",
            "gpt-4o-mini",
            "--api-key",
            "sk-forbidden",
        ],
    )?;
    assert_eq!(bad_key_flag.status.code(), Some(2));

    let secret = "sk-cm1-secret-value-999999999999";
    let add_ok = run_cli_stdin(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "add",
            "--id",
            "prof1",
            "--protocol",
            "openai_compatible",
            "--model",
            "gpt-4o-mini",
            "--base-url",
            "https://api.example.invalid/v1",
            "--reasoning-effort",
            "low",
            "--max-output-tokens",
            "8192",
            "--with-api-key",
            "--json",
        ],
        format!("{secret}\n").as_bytes(),
    )?;
    assert!(
        add_ok.status.success(),
        "models add failed: {}",
        String::from_utf8_lossy(&add_ok.stderr)
    );
    assert!(!String::from_utf8_lossy(&add_ok.stdout).contains(secret));
    assert!(!String::from_utf8_lossy(&add_ok.stderr).contains(secret));
    let added = parse_json(&add_ok.stdout)?;
    assert_eq!(added["reasoning_effort"], "low");
    assert_eq!(added["max_output_tokens"], 8192);
    assert_eq!(added["has_api_key"], true);

    // 4. `models list` text and JSON expose reasoning_effort and max_output_tokens
    let list_json_out = run_cli(bin, &["--workspace", ws_s, "models", "list", "--json"])?;
    assert!(list_json_out.status.success());
    let list_json = parse_json(&list_json_out.stdout)?;
    assert_eq!(list_json["profiles"][0]["reasoning_effort"], "low");
    assert_eq!(list_json["profiles"][0]["max_output_tokens"], 8192);

    let list_text_out = run_cli(bin, &["--workspace", ws_s, "models", "list"])?;
    assert!(list_text_out.status.success());
    let list_text = String::from_utf8_lossy(&list_text_out.stdout);
    assert!(list_text.contains("reasoning=low"));
    assert!(list_text.contains("max_tokens=8192"));

    // 5. Partial `models update` preserves omitted fields and stored key
    let upd_model = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "update",
            "prof1",
            "--model",
            "gpt-4.1",
            "--json",
        ],
    )?;
    assert!(
        upd_model.status.success(),
        "models update failed: {}",
        String::from_utf8_lossy(&upd_model.stderr)
    );
    let upd_model_json = parse_json(&upd_model.stdout)?;
    assert_eq!(upd_model_json["model_id"], "gpt-4.1");
    assert_eq!(upd_model_json["base_url"], added["base_url"]);
    assert_eq!(
        upd_model_json["base_url"],
        "https://api.example.invalid/v1/chat/completions"
    );
    assert_eq!(upd_model_json["reasoning_effort"], "low");
    assert_eq!(upd_model_json["max_output_tokens"], 8192);
    assert_eq!(upd_model_json["has_api_key"], true);

    // `--reasoning-effort none` vs `auto`
    let upd_none = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "update",
            "prof1",
            "--reasoning-effort",
            "none",
            "--json",
        ],
    )?;
    assert!(upd_none.status.success());
    assert_eq!(parse_json(&upd_none.stdout)?["reasoning_effort"], "none");

    let upd_auto = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "update",
            "prof1",
            "--reasoning-effort",
            "auto",
            "--json",
        ],
    )?;
    assert!(upd_auto.status.success());
    assert!(parse_json(&upd_auto.stdout)?["reasoning_effort"].is_null());

    // `--clear-*` resets fields while keeping key
    let upd_set = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "update",
            "prof1",
            "--reasoning-effort",
            "medium",
            "--json",
        ],
    )?;
    assert!(upd_set.status.success());

    let upd_clear_meta = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "update",
            "prof1",
            "--clear-reasoning-effort",
            "--clear-max-output-tokens",
            "--clear-base-url",
            "--json",
        ],
    )?;
    assert!(upd_clear_meta.status.success());
    let cleared_meta = parse_json(&upd_clear_meta.stdout)?;
    assert!(cleared_meta["reasoning_effort"].is_null());
    assert!(cleared_meta["max_output_tokens"].is_null());
    assert!(cleared_meta["base_url"].is_null());
    assert_eq!(cleared_meta["has_api_key"], true);

    // Conflict between `--clear-api-key` and `--with-api-key`
    let key_conflict = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "update",
            "prof1",
            "--clear-api-key",
            "--with-api-key",
        ],
    )?;
    assert_eq!(key_conflict.status.code(), Some(2));

    // `--clear-api-key` without `--yes` exits 4 on non-TTY without wiping key
    let no_yes_clear = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "update",
            "prof1",
            "--clear-api-key",
        ],
    )?;
    assert_eq!(no_yes_clear.status.code(), Some(4));

    let clear_key_ok = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "models",
            "update",
            "prof1",
            "--clear-api-key",
            "--yes",
            "--json",
        ],
    )?;
    assert!(clear_key_ok.status.success());
    assert_eq!(parse_json(&clear_key_ok.stdout)?["has_api_key"], false);

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c1_2_distill_and_stdin_piping() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let empty_ws = temp_ws("c1_2")?;
    let ws_s = ws_str(&empty_ws)?;

    // 1. Zero-DB `distill --json` redacts secrets without creating `.prompt2aws`
    let distill_json_out = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "distill",
            "Build serverless API; key AKIAIOSFODNN7EXAMPLE",
            "--provider",
            "mock",
            "--json",
        ],
    )?;
    assert!(
        distill_json_out.status.success(),
        "distill --json failed: {}",
        String::from_utf8_lossy(&distill_json_out.stderr)
    );
    assert!(!empty_ws.join(".prompt2aws").exists());
    let distill_stdout = String::from_utf8_lossy(&distill_json_out.stdout);
    assert!(!distill_stdout.contains("AKIAIOSFODNN7EXAMPLE"));
    let dj = parse_json(&distill_json_out.stdout)?;
    assert_eq!(dj["mode"], "deterministic");
    assert!(dj["prompt_redactions"].as_u64().unwrap_or(0) >= 1);
    assert!(dj["brief_markdown"]
        .as_str()
        .is_some_and(|s| s.contains("## Explicit Non-Goals")));

    // 2. Reject piping `distill --json` directly into `generate --prompt-file -`
    let bad_pipe = run_cli_stdin(
        bin,
        &[
            "--workspace",
            ws_s,
            "generate",
            "--prompt-file",
            "-",
            "--provider",
            "mock",
            "--dry-run",
        ],
        &distill_json_out.stdout,
    )?;
    assert_eq!(bad_pipe.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad_pipe.stderr).contains("distill --json"));

    // 3. Pipe plain Markdown `distill` stdout -> `generate --prompt-file - --dry-run --json`
    let distill_md = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "distill",
            "Design API Gateway with Lambda and DynamoDB",
            "--provider",
            "mock",
        ],
    )?;
    assert!(distill_md.status.success());
    assert!(!empty_ws.join(".prompt2aws").exists());

    let piped_gen = run_cli_stdin(
        bin,
        &[
            "--workspace",
            ws_s,
            "generate",
            "--prompt-file",
            "-",
            "--title",
            "Piped Architecture",
            "--provider",
            "mock",
            "--dry-run",
            "--json",
        ],
        &distill_md.stdout,
    )?;
    assert!(
        piped_gen.status.success(),
        "piped generate failed: {}",
        String::from_utf8_lossy(&piped_gen.stderr)
    );
    let piped_json = parse_json(&piped_gen.stdout)?;
    assert_eq!(
        piped_json["proposed_document"]["meta"]["title"],
        "Piped Architecture"
    );
    assert!(!empty_ws.join(".prompt2aws").exists());

    // 4. `distill --out` zero-DB atomic write & overwrite confirmation guard (`exit 4` without `--yes`)
    let out_brief = empty_ws.join("brief.md");
    let distill_write = Command::new(bin)
        .current_dir(&empty_ws)
        .args([
            "--workspace",
            ws_s,
            "distill",
            "Build ECS backend",
            "--provider",
            "mock",
            "--out",
            "brief.md",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(distill_write.status.success());
    assert!(out_brief.is_file());
    assert!(!empty_ws.join(".prompt2aws").exists());

    let overwrite_no_yes = Command::new(bin)
        .current_dir(&empty_ws)
        .args([
            "--workspace",
            ws_s,
            "distill",
            "Build ECS backend",
            "--provider",
            "mock",
            "--out",
            "brief.md",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert_eq!(overwrite_no_yes.status.code(), Some(4));

    let overwrite_yes = Command::new(bin)
        .current_dir(&empty_ws)
        .args([
            "--workspace",
            ws_s,
            "distill",
            "Build ECS backend",
            "--provider",
            "mock",
            "--out",
            "brief.md",
            "--yes",
        ])
        .stdin(Stdio::null())
        .output()?;
    assert!(overwrite_yes.status.success());

    let _ = fs::remove_dir_all(&empty_ws);
    Ok(())
}

#[test]
fn c1_3_docs_history_undo_redo_annotations_and_drawio() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("c1_3")?;
    let ws_s = ws_str(&ws)?;
    let golden_s = ws_str(&golden)?;

    // 1. Create doc (v0) + two edits (v1, v2) and verify `docs history|undo|redo`
    let create_out = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "ws-hist",
            "--title",
            "History Doc",
            "--json",
        ],
    )?;
    assert!(create_out.status.success());

    for prompt in ["Add lambda api", "Add sqs queue"] {
        let ed = run_cli(
            bin,
            &[
                "--workspace",
                ws_s,
                "edit",
                "--doc",
                "ws-hist",
                prompt,
                "--provider",
                "mock",
                "--yes",
                "--json",
            ],
        )?;
        assert!(
            ed.status.success(),
            "edit failed: {}",
            String::from_utf8_lossy(&ed.stderr)
        );
    }

    let hist_out = run_cli(
        bin,
        &["--workspace", ws_s, "docs", "history", "ws-hist", "--json"],
    )?;
    assert!(hist_out.status.success());
    let hj = parse_json(&hist_out.stdout)?;
    assert_eq!(hj["document_revision"], 2);
    assert_eq!(hj["can_undo"], true);
    assert_eq!(hj["can_redo"], false);
    assert_eq!(hj["redo_count"], 0);
    assert_eq!(hj["versions"].as_array().map(|v| v.len()), Some(3));

    // Non-TTY undo without `--yes` exits 4; stale `--expected-revision 999` exits 3
    let undo_no_yes = run_cli(bin, &["--workspace", ws_s, "docs", "undo", "ws-hist"])?;
    assert_eq!(undo_no_yes.status.code(), Some(4));

    let undo_stale = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "undo",
            "ws-hist",
            "--expected-revision",
            "999",
            "--yes",
        ],
    )?;
    assert_eq!(undo_stale.status.code(), Some(3));

    // Undo (rev 2 -> rev 3), then Redo (rev 3 -> rev 4)
    let undo_ok = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "undo",
            "ws-hist",
            "--expected-revision",
            "2",
            "--yes",
            "--json",
        ],
    )?;
    assert!(
        undo_ok.status.success(),
        "docs undo failed: {}",
        String::from_utf8_lossy(&undo_ok.stderr)
    );
    let uj = parse_json(&undo_ok.stdout)?;
    assert_eq!(uj["action"], "undo");
    assert_eq!(uj["document_revision"], 3);
    assert_eq!(uj["history"]["can_undo"], true);
    assert_eq!(uj["history"]["can_redo"], true);
    assert_eq!(uj["history"]["redo_count"], 1);

    let redo_ok = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "redo",
            "ws-hist",
            "--expected-revision",
            "3",
            "--yes",
            "--json",
        ],
    )?;
    assert!(redo_ok.status.success());
    let rj = parse_json(&redo_ok.stdout)?;
    assert_eq!(rj["action"], "redo");
    assert_eq!(rj["document_revision"], 4);
    assert_eq!(rj["history"]["can_redo"], false);

    // Undo again (rev 4 -> rev 5), mutate via `docs pages add` (rev 5 -> rev 6) => clears redo stack
    let undo_again = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "undo",
            "ws-hist",
            "--yes",
            "--json",
        ],
    )?;
    assert!(undo_again.status.success());
    let page_add = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "pages",
            "add",
            "ws-hist",
            "--name",
            "Second Page",
            "--expected-revision",
            "5",
            "--json",
        ],
    )?;
    assert!(page_add.status.success());

    let redo_cleared = run_cli(
        bin,
        &["--workspace", ws_s, "docs", "redo", "ws-hist", "--yes"],
    )?;
    assert_eq!(redo_cleared.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&redo_cleared.stderr).contains("NO_REDO_TARGET"));

    // Undo past v0 root on a fresh doc exits 1 with `[NO_UNDO_TARGET]`
    let create_root = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "create",
            "--sample",
            "blank",
            "--id",
            "ws-root",
            "--json",
        ],
    )?;
    assert!(create_root.status.success());
    let undo_root = run_cli(
        bin,
        &["--workspace", ws_s, "docs", "undo", "ws-root", "--yes"],
    )?;
    assert_eq!(undo_root.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&undo_root.stderr).contains("NO_UNDO_TARGET"));

    // 2. Seed annotation doc & typed MCP proposal -> verify `docs pages list` & `proposals show --section annotations`
    let db_path = ws.join(".prompt2aws").join("prompt2aws.sqlite");
    let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: ws.clone(),
        db_path,
        ..Default::default()
    }))?;
    let mut ann_doc = parse_yaml(&fs::read_to_string(&golden)?)?;
    ann_doc.meta.id = "ann-doc".to_string();
    ann_doc.document_revision = 0;
    ann_doc.pages[0].topology.annotations.push(Annotation {
        id: "ann_note_1".to_string(),
        kind: AnnotationKind::Note,
        text: "Primary API boundary note".to_string(),
        attach_to: None,
        parent: None,
    });
    let now = now_secs()?;
    container.services.document_commands().save_document(
        None,
        &ann_doc,
        &ApprovalActor::CliUser,
        "seed annotation doc",
        None,
        now,
    )?;
    let fp = fingerprint_topology(&ann_doc)?;
    let mut prop_doc = ann_doc.clone();
    prop_doc.pages[0].topology.annotations.push(Annotation {
        id: "ann_callout_2".to_string(),
        kind: AnnotationKind::Callout,
        text: "Secondary failover callout".to_string(),
        attach_to: None,
        parent: None,
    });
    container
        .services
        .proposal_workflow()
        .dispatch()
        .create_signed_typed_mcp_proposal(CreateTypedMcpProposalRequest {
            proposal_id: "prop_ann_1".to_string(),
            document_id: "ann-doc".to_string(),
            subtype: ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_document_revision: 0,
            base_topology_fingerprint: fp,
            proposer_actor: ApprovalActor::McpAgent {
                client: "claude".to_string(),
            },
            proposed_document: prop_doc,
            diff: serde_json::json!({ "patch_summary": "Add callout annotation" }),
            approval_binding: None,
            engine_version: "0.1.0".to_string(),
            created_at_epoch_secs: now + 1,
            ttl_secs: 900,
        })?;
    drop(container);

    let pages_json_out = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "pages",
            "list",
            "ann-doc",
            "--json",
        ],
    )?;
    assert!(pages_json_out.status.success());
    let pj = parse_json(&pages_json_out.stdout)?;
    assert_eq!(pj["pages"][0]["annotations"], 1);

    let pages_text_out = run_cli(
        bin,
        &["--workspace", ws_s, "docs", "pages", "list", "ann-doc"],
    )?;
    assert!(pages_text_out.status.success());
    assert!(String::from_utf8_lossy(&pages_text_out.stdout).contains("annotations=1"));

    let prop_summary = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "proposals",
            "show",
            "prop_ann_1",
            "--section",
            "summary",
            "--json",
        ],
    )?;
    assert!(prop_summary.status.success());
    let psj = parse_json(&prop_summary.stdout)?;
    assert_eq!(
        psj["proposed_document_meta"]["section_view"]["annotations"],
        2
    );

    let prop_anns = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "proposals",
            "show",
            "prop_ann_1",
            "--section",
            "annotations",
            "--json",
        ],
    )?;
    assert!(prop_anns.status.success());
    let paj = parse_json(&prop_anns.stdout)?;
    let sec_view = &paj["proposed_document_meta"]["section_view"];
    assert_eq!(sec_view["section"], "annotations");
    assert_eq!(sec_view["total"], 2);
    assert_eq!(sec_view["items"][1]["id"], "ann_callout_2");

    // 3. `render --format drawio-xml` alias works
    let drawio_out = run_cli(bin, &["render", golden_s, "--format", "drawio-xml"])?;
    assert!(
        drawio_out.status.success(),
        "render --format drawio-xml failed: {}",
        String::from_utf8_lossy(&drawio_out.stderr)
    );
    let drawio_xml = String::from_utf8_lossy(&drawio_out.stdout);
    assert!(drawio_xml.contains("<mxfile"));

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c1_4_waivers_sarif_and_guardrails() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("c1_4")?;
    let golden_s = ws_str(&golden)?;
    let now = now_secs()?;

    // Baseline strict guardrails fail and give us live open finding IDs to waive.
    let baseline = run_cli(
        bin,
        &["review", golden_s, "--budget", "10", "--format", "json"],
    )?;
    assert!(baseline.status.success());
    let baseline_json = parse_json(&baseline.stdout)?;
    let open_ids: Vec<String> = baseline_json["review"]["findings"]
        .as_array()
        .ok_or("missing findings array")?
        .iter()
        .filter(|f| f["status"] == "open")
        .filter_map(|f| f["finding_id"].as_str().map(str::to_string))
        .collect();
    assert!(!open_ids.is_empty());

    let secret_in_note = "sk-waiver-secret-do-not-leak-999999";
    let valid_waivers: Vec<Value> = open_ids
        .iter()
        .enumerate()
        .map(|(i, fid)| {
            serde_json::json!({
                "waiver_id": format!("w-active-{i}"),
                "finding_id": fid,
                "reason": format!("Approved risk with leaked {secret_in_note}"),
                "owner": "platform-sec",
                "created_at_epoch_secs": now.saturating_sub(600),
                "expires_at_epoch_secs": now.saturating_add(86_400),
                "approved_by": "ciso",
                "source_revision": 1
            })
        })
        .collect();

    let yaml_path = ws.join("waivers.yaml");
    let mut yaml_doc = String::new();
    for w in &valid_waivers {
        yaml_doc.push_str(&format!(
            "- waiver_id: {}\n  finding_id: {}\n  reason: {:?}\n  owner: platform-sec\n  created_at_epoch_secs: {}\n  expires_at_epoch_secs: {}\n  approved_by: ciso\n  source_revision: 1\n",
            w["waiver_id"].as_str().unwrap_or_default(),
            w["finding_id"].as_str().unwrap_or_default(),
            w["reason"].as_str().unwrap_or_default(),
            w["created_at_epoch_secs"].as_u64().unwrap_or(0),
            w["expires_at_epoch_secs"].as_u64().unwrap_or(0),
        ));
    }
    fs::write(&yaml_path, &yaml_doc)?;

    let json_envelope_path = ws.join("waivers.json");
    fs::write(
        &json_envelope_path,
        serde_json::to_string_pretty(&serde_json::json!({
            "schema_version": 1,
            "waivers": valid_waivers
        }))?,
    )?;

    // 1. YAML waivers turn strict guardrails from blocked -> PASS (`exit 0`)
    let gr_waived = run_cli(
        bin,
        &[
            "guardrails",
            golden_s,
            "--strict",
            "--budget",
            "10",
            "--waivers",
            ws_str(&yaml_path)?,
            "--json",
        ],
    )?;
    assert!(
        gr_waived.status.success(),
        "guardrails --waivers failed: {}",
        String::from_utf8_lossy(&gr_waived.stderr)
    );
    let gr_waived_json = parse_json(&gr_waived.stdout)?;
    assert_eq!(gr_waived_json["guardrail_passed"], true);
    assert_eq!(gr_waived_json["summary"]["blocking_guardrails"], 0);
    assert_eq!(
        gr_waived_json["summary"]["waived_count"].as_u64(),
        Some(open_ids.len() as u64)
    );

    // 2. JSON `{schema_version:1, waivers:[...]}` + `review --format sarif` exposes
    //    `informationUri`, `active_waiver_id`, and redacted SARIF `suppressions`
    let sarif_out = run_cli(
        bin,
        &[
            "review",
            golden_s,
            "--budget",
            "10",
            "--waivers",
            ws_str(&json_envelope_path)?,
            "--format",
            "sarif",
        ],
    )?;
    assert!(sarif_out.status.success());
    let sarif_str = String::from_utf8_lossy(&sarif_out.stdout);
    assert!(!sarif_str.contains(secret_in_note));
    let sarif = parse_json(&sarif_out.stdout)?;
    let run = &sarif["runs"][0];
    assert_eq!(
        run["tool"]["driver"]["informationUri"],
        env!("CARGO_PKG_REPOSITORY")
    );
    assert_eq!(
        run["properties"]["waived_count"].as_u64(),
        Some(open_ids.len() as u64)
    );
    let waived_result = run["results"]
        .as_array()
        .ok_or("missing sarif results")?
        .iter()
        .find(|r| r["properties"]["status"] == "waived")
        .ok_or("expected waived finding in SARIF results")?;
    assert!(waived_result["properties"]["active_waiver_id"]
        .as_str()
        .is_some_and(|id| id.starts_with("w-active-")));
    assert_eq!(waived_result["suppressions"][0]["kind"], "external");
    assert_eq!(waived_result["suppressions"][0]["status"], "accepted");

    // 3. Expired waivers revert to open and `--fail-on-expired-waivers` exits 1
    let expired_path = ws.join("expired.json");
    fs::write(
        &expired_path,
        serde_json::to_string_pretty(&serde_json::json!([{
            "waiver_id": "w-expired-0",
            "finding_id": open_ids[0],
            "reason": "Old exception",
            "owner": "platform-sec",
            "created_at_epoch_secs": 1_700_000_000,
            "expires_at_epoch_secs": 1_700_000_600,
            "approved_by": "ciso",
            "source_revision": 1
        }]))?,
    )?;
    let expired_warn = run_cli(
        bin,
        &[
            "review",
            golden_s,
            "--budget",
            "10",
            "--waivers",
            ws_str(&expired_path)?,
            "--format",
            "json",
        ],
    )?;
    assert!(expired_warn.status.success());
    assert!(String::from_utf8_lossy(&expired_warn.stderr).contains("expired"));
    let ew_json = parse_json(&expired_warn.stdout)?;
    assert_eq!(ew_json["review"]["summary"]["expired_waivers_count"], 1);
    assert_eq!(ew_json["review"]["summary"]["waived_count"], 0);

    let fail_rev = run_cli(
        bin,
        &[
            "review",
            golden_s,
            "--budget",
            "10",
            "--waivers",
            ws_str(&expired_path)?,
            "--fail-on-expired-waivers",
            "--format",
            "json",
        ],
    )?;
    assert_eq!(fail_rev.status.code(), Some(1));

    let fail_gr = run_cli(
        bin,
        &[
            "guardrails",
            golden_s,
            "--budget",
            "10",
            "--waivers",
            ws_str(&expired_path)?,
            "--fail-on-expired-waivers",
            "--json",
        ],
    )?;
    assert_eq!(fail_gr.status.code(), Some(1));

    // 4. Reject malformed, wrong-extension, oversized, and symlink waivers (exit 2)
    let bad_schema = ws.join("bad_schema.json");
    fs::write(&bad_schema, r#"{"schema_version":99,"waivers":[]}"#)?;
    let bad_schema_out = run_cli(
        bin,
        &["review", golden_s, "--waivers", ws_str(&bad_schema)?],
    )?;
    assert_eq!(bad_schema_out.status.code(), Some(2));

    let dup_ids = ws.join("dup_ids.json");
    fs::write(
        &dup_ids,
        serde_json::to_string_pretty(&serde_json::json!([
            {
                "waiver_id": "dup-1",
                "finding_id": open_ids[0],
                "reason": "First",
                "owner": "sec",
                "created_at_epoch_secs": now.saturating_sub(100),
                "expires_at_epoch_secs": now.saturating_add(1000),
                "approved_by": "lead",
                "source_revision": 1
            },
            {
                "waiver_id": "dup-1",
                "finding_id": open_ids[0],
                "reason": "Second",
                "owner": "sec",
                "created_at_epoch_secs": now.saturating_sub(100),
                "expires_at_epoch_secs": now.saturating_add(1000),
                "approved_by": "lead",
                "source_revision": 1
            }
        ]))?,
    )?;
    let dup_out = run_cli(bin, &["review", golden_s, "--waivers", ws_str(&dup_ids)?])?;
    assert_eq!(dup_out.status.code(), Some(2));

    let bad_ext = ws.join("waivers.txt");
    fs::write(&bad_ext, "[]")?;
    let bad_ext_out = run_cli(bin, &["review", golden_s, "--waivers", ws_str(&bad_ext)?])?;
    assert_eq!(bad_ext_out.status.code(), Some(2));

    let too_big = ws.join("oversized.json");
    fs::write(&too_big, vec![b' '; 513 * 1024])?;
    let too_big_out = run_cli(bin, &["review", golden_s, "--waivers", ws_str(&too_big)?])?;
    assert_eq!(too_big_out.status.code(), Some(2));

    let sym_waivers = ws.join("sym_waivers.yaml");
    #[cfg(unix)]
    let sym_res = std::os::unix::fs::symlink(&yaml_path, &sym_waivers);
    #[cfg(windows)]
    let sym_res = std::os::windows::fs::symlink_file(&yaml_path, &sym_waivers);
    if sym_res.is_ok() {
        let sym_out = run_cli(
            bin,
            &["review", golden_s, "--waivers", ws_str(&sym_waivers)?],
        )?;
        assert_eq!(sym_out.status.code(), Some(2));
    }

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c1_5_doctor_db_v8_parity() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("c1_5")?;
    let ws_s = ws_str(&ws)?;

    let created = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "v8-doc",
            "--json",
        ],
    )?;
    assert!(created.status.success());

    let doctor = run_cli(bin, &["--workspace", ws_s, "doctor", "--json"])?;
    assert!(doctor.status.success());
    let dj = parse_json(&doctor.stdout)?;
    assert_eq!(dj["checks"]["database"]["state"], "ready");
    assert_eq!(
        dj["checks"]["database"]["schema_version"],
        CURRENT_DB_MIGRATION_VERSION
    );
    assert_eq!(CURRENT_DB_MIGRATION_VERSION, 9);

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

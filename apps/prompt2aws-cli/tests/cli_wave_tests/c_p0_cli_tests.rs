//! Acceptance integration tests for Milestone `M1-CLI-P0` (`C-P0-1` -> `C-P0-5`).

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use p2a_application::{
    compute_workspace_id_hash, CreateTypedMcpProposalRequest, LoopbackRuntimeDescriptor,
    ProposalSubtype, RUNTIME_DESCRIPTOR_REL_PATH,
};
use p2a_catalog::compute_catalog_content_hash;
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::ApprovalActor;
use p2a_schema::catalog::{
    CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
};
use p2a_schema::{canonicalize_document, fingerprint_topology, parse_yaml, CatalogEntryKind};
use serde_json::Value;

type TestResult = Result<(), Box<dyn Error>>;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn fixture_path(rel: &str) -> PathBuf {
    repo_root().join(rel)
}

fn temp_ws(tag: &str) -> Result<PathBuf, Box<dyn Error>> {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_cp0_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn now_secs() -> Result<u64, Box<dyn Error>> {
    Ok(4_102_444_800)
}

fn run_cli(bin: &str, args: &[&str]) -> Result<std::process::Output, Box<dyn Error>> {
    Ok(Command::new(bin).args(args).stdin(Stdio::null()).output()?)
}

fn write_runtime_descriptor(ws: &Path, port: u16) -> Result<(), Box<dyn Error>> {
    let canon_ws = fs::canonicalize(ws)?;
    let ws_hash = compute_workspace_id_hash(&canon_ws.to_string_lossy());
    let desc = LoopbackRuntimeDescriptor::new(
        ws_hash,
        4242,
        "srv-cp0-01".to_string(),
        "127.0.0.1".to_string(),
        port,
        false,
        now_secs()?,
    )?;
    let path = ws.join(RUNTIME_DESCRIPTOR_REL_PATH);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, desc.to_pretty_json()?)?;
    Ok(())
}

fn build_verified_mock_catalog(dir: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(dir.join("icons").join("services").join("compute"))?;
    let svg_rel = "icons/services/compute/amazon-ec2.svg".to_string();
    let svg_bytes =
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\"><rect width=\"64\" height=\"64\"/></svg>"
            .to_vec();
    fs::write(dir.join(&svg_rel), &svg_bytes)?;

    let mut assets = BTreeMap::new();
    assets.insert(svg_rel.clone(), svg_bytes);

    let mut catalog = GeneratedCatalog {
        schema_version: 2,
        source: CatalogSource {
            page_url: "https://aws.amazon.com/architecture/icons/".to_string(),
            archive_url: None,
            archive_sha256: "0".repeat(64),
            release_date: Some("2025-07-31".to_string()),
            retrieved_at: None,
        },
        content_hash: String::new(),
        counts: CatalogCounts {
            categories: 1,
            services: 1,
            resources: 0,
            groups: 0,
        },
        categories: vec![CatalogCategory {
            slug: "compute".to_string(),
            name: "Compute".to_string(),
        }],
        icons: vec![CatalogIconEntry {
            id: "service:compute:amazon-ec2".to_string(),
            kind: CatalogEntryKind::Service,
            name: "Amazon EC2".to_string(),
            full_name: None,
            slug: "amazon-ec2".to_string(),
            category: Some("compute".to_string()),
            service_entry_id: None,
            aka: Some("EC2".to_string()),
            asset: svg_rel,
            asset_dark: None,
        }],
    };
    catalog.content_hash = compute_catalog_content_hash(&catalog, &assets)?;
    fs::write(
        dir.join("catalog.generated.json"),
        serde_json::to_string_pretty(&catalog)?,
    )?;
    Ok(())
}

#[test]
fn c_p0_1_handoff_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("cp0_1")?;
    let ws_s = ws.to_str().ok_or("non-utf8 ws")?;
    let db_path = ws.join(".prompt2aws").join("prompt2aws.sqlite");
    let db_s = db_path.to_str().ok_or("non-utf8 db")?;
    let cat_dir = ws.join("cat");
    build_verified_mock_catalog(&cat_dir)?;
    let cat_s = cat_dir.to_str().ok_or("non-utf8 cat")?;

    // 1. `--page` without `--doc` returns validation error (`PAGE_REQUIRES_DOC`, exit 1).
    let page_no_doc = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--error-format",
            "json",
            "open",
            "--page",
            "p2",
        ],
    )?;
    assert_eq!(page_no_doc.status.code(), Some(1));
    let pnd_err: Value = serde_json::from_slice(&page_no_doc.stderr)?;
    assert_eq!(pnd_err["error_code"], "PAGE_REQUIRES_DOC");

    // 2. Missing descriptor propagates `--workspace`, `--db`, `--catalog` in `start_server_argv`.
    let missing_open = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--catalog",
            cat_s,
            "open",
            "--json",
        ],
    )?;
    assert!(missing_open.status.success());
    let mj: Value = serde_json::from_slice(&missing_open.stdout)?;
    assert_eq!(
        mj["start_server_argv"],
        serde_json::json!([
            "prompt2aws-server",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--catalog",
            cat_s
        ])
    );

    let missing_text = run_cli(bin, &["--workspace", ws_s, "open", "--doc", "d1"])?;
    assert!(missing_text.status.success());
    let mt_out = String::from_utf8_lossy(&missing_text.stdout);
    assert!(!mt_out.contains("[\"prompt2aws\""));
    assert!(mt_out.contains("Next CLI"));

    // 3. Valid descriptor + `--doc d1 --page p2 --proposal pr1` emits exact fragment order.
    write_runtime_descriptor(&ws, 47831)?;
    let ok_open = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "open",
            "--doc",
            "d1",
            "--page",
            "p2",
            "--proposal",
            "pr1",
            "--json",
        ],
    )?;
    assert!(
        ok_open.status.success(),
        "open failed: {}",
        String::from_utf8_lossy(&ok_open.stderr)
    );
    let oj: Value = serde_json::from_slice(&ok_open.stdout)?;
    assert_eq!(
        oj["web_canvas_url"],
        "http://127.0.0.1:47831/#doc=d1&page=p2&proposal=pr1"
    );
    assert_eq!(oj["page_id"], "p2");

    // 4. Seed DB doc with 1 page -> `open --doc d1 --page missing_pg` returns `PAGE_NOT_FOUND` (exit 1).
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    {
        let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
            workspace_dir: ws.clone(),
            db_path: db_path.clone(),
            ..Default::default()
        }))?;
        let mut doc = parse_yaml(&fs::read_to_string(&golden)?)?;
        doc.meta.id = "d1".to_string();
        doc.document_revision = 0;
        let now = now_secs()?;
        container.services.document_commands().save_document(
            None,
            &doc,
            &ApprovalActor::CliUser,
            "seed d1",
            None,
            now,
        )?;
    }

    let bad_page = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--error-format",
            "json",
            "open",
            "--doc",
            "d1",
            "--page",
            "nonexistent_pg",
        ],
    )?;
    assert_eq!(bad_page.status.code(), Some(1));
    let bp_err: Value = serde_json::from_slice(&bad_page.stderr)?;
    assert_eq!(bp_err["error_code"], "PAGE_NOT_FOUND");
    assert!(bp_err["message"]
        .as_str()
        .is_some_and(|m| m.contains("available pages:")));

    // 5. `proposals list --json` propagates `start_server_argv` when descriptor is absent.
    fs::remove_file(ws.join(RUNTIME_DESCRIPTOR_REL_PATH))?;
    let prop_list = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--catalog",
            cat_s,
            "proposals",
            "list",
            "--json",
        ],
    )?;
    assert!(prop_list.status.success());
    let plj: Value = serde_json::from_slice(&prop_list.stdout)?;
    assert_eq!(
        plj["handoff"]["start_server_argv"],
        serde_json::json!([
            "prompt2aws-server",
            "--workspace",
            ws_s,
            "--db",
            db_s,
            "--catalog",
            cat_s
        ])
    );

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c_p0_2_human_output_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("cp0_2")?;
    let ws_s = ws.to_str().ok_or("non-utf8 ws")?;
    let db_path = ws.join(".prompt2aws").join("prompt2aws.sqlite");

    // Seed doc + proposal
    {
        let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
            workspace_dir: ws.clone(),
            db_path,
            ..Default::default()
        }))?;
        let mut doc = parse_yaml(&fs::read_to_string(&golden)?)?;
        doc.meta.id = "doc-human".to_string();
        doc.document_revision = 0;
        let now = now_secs()?;
        container.services.document_commands().save_document(
            None,
            &doc,
            &ApprovalActor::CliUser,
            "seed doc-human",
            None,
            now,
        )?;
        let fp = fingerprint_topology(&doc)?;
        let mut patched = doc.clone();
        patched.meta.title = "Patched Title".to_string();
        container
            .services
            .proposal_workflow()
            .dispatch()
            .create_signed_typed_mcp_proposal(CreateTypedMcpProposalRequest {
                proposal_id: "prop_human_1".to_string(),
                document_id: "doc-human".to_string(),
                subtype: ProposalSubtype::TopologyPatch,
                is_pre_document_draft: false,
                base_document_revision: 0,
                base_topology_fingerprint: fp,
                proposer_actor: ApprovalActor::McpAgent {
                    client: "claude".to_string(),
                },
                proposed_document: patched,
                diff: serde_json::json!({
                    "patch_summary": "Update doc title",
                    "added_nodes": ["n_extra"],
                    "bullet_lines": ["+ node 'n_extra' (Lambda)"]
                }),
                approval_binding: None,
                engine_version: "0.1.0".to_string(),
                created_at_epoch_secs: now,
                ttl_secs: 900,
            })?;
    }

    // 1. `proposals show` text mode shows Diff, Validation, --page/--section, ISO-8601 + TTL, copyable CLI.
    let show_text = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "proposals",
            "show",
            "prop_human_1",
            "--page",
            "0",
            "--section",
            "nodes",
        ],
    )?;
    assert!(
        show_text.status.success(),
        "proposals show failed: {}",
        String::from_utf8_lossy(&show_text.stderr)
    );
    let st = String::from_utf8_lossy(&show_text.stdout);
    assert!(st.contains("Diff:      Update doc title"));
    assert!(st.contains("DiffCounts:"));
    assert!(st.contains("Validation:"));
    assert!(st.contains("Page[0] nodes"));
    assert!(st.contains("(expires in "));
    assert!(st.contains("Inspect with CLI: prompt2aws proposals show prop_human_1 --doc doc-human"));
    assert!(!st.contains("CliArgv:"));

    // 2. `doctor` text mode includes `byok` line.
    let doc_text = run_cli(bin, &["--workspace", ws_s, "doctor"])?;
    assert!(doc_text.status.success());
    let dt = String::from_utf8_lossy(&doc_text.stdout);
    assert!(dt.contains("  byok      :"));

    // 3. `auth status` aligns columns, includes `ollama`, and reports `source:` in text & JSON.
    let auth_text = run_cli(bin, &["--workspace", ws_s, "auth", "status"])?;
    assert!(auth_text.status.success());
    let at = String::from_utf8_lossy(&auth_text.stdout);
    assert!(at.contains("anthropic_compatible"));
    assert!(at.contains("ollama"));
    assert!(at.contains("(source:"));

    let auth_json = run_cli(bin, &["--workspace", ws_s, "auth", "status", "--json"])?;
    assert!(auth_json.status.success());
    let aj: Value = serde_json::from_slice(&auth_json.stdout)?;
    assert_eq!(aj["ollama"], "configured");
    assert_eq!(aj["details"]["ollama"]["source"], "local");

    // 4. `guardrails`, `sync diff`, and `simulate` text modes contain ZERO raw `{:?}` arrays/enums.
    let golden_s = golden.to_str().ok_or("non-utf8 golden")?;
    let gr_text = run_cli(bin, &["guardrails", golden_s])?;
    let gr_out = String::from_utf8_lossy(&gr_text.stdout);
    assert!(
        !gr_out.contains("[\""),
        "unexpected Debug list in guardrails: {gr_out}"
    );

    let tf_file = ws.join("sample.tf");
    fs::write(
        &tf_file,
        "resource \"aws_s3_bucket\" \"b\" { bucket = \"x\" }\n",
    )?;
    let tf_s = tf_file.to_str().ok_or("non-utf8 tf")?;
    let sync_text = run_cli(
        bin,
        &[
            "sync",
            "diff",
            "--diagram",
            golden_s,
            "--source",
            tf_s,
            "--kind",
            "terraform",
        ],
    )?;
    assert!(sync_text.status.success());
    let sy = String::from_utf8_lossy(&sync_text.stdout);
    assert!(!sy.contains("AddedInSource") && !sy.contains("RemovedFromSource"));

    let sim_text = run_cli(bin, &["simulate", golden_s])?;
    assert!(sim_text.status.success());
    let sm = String::from_utf8_lossy(&sim_text.stdout);
    assert!(sm.contains("status=succeeded") || sm.contains("status=failed"));

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c_p0_3_json_streams_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_s = golden.to_str().ok_or("non-utf8 golden")?;
    let ws = temp_ws("cp0_3")?;
    let ws_s = ws.to_str().ok_or("non-utf8 ws")?;

    // 1. `render --out a.svg --json` writes SVG to file, JSON to stdout, and leaves stderr empty.
    let out_svg = ws.join("a.svg");
    let out_svg_s = out_svg.to_str().ok_or("non-utf8 svg")?;
    let render_ok = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "render",
            golden_s,
            "--format",
            "svg",
            "--out",
            out_svg_s,
            "--yes",
            "--json",
        ],
    )?;
    assert!(
        render_ok.status.success(),
        "render --json failed: {}",
        String::from_utf8_lossy(&render_ok.stderr)
    );
    assert!(out_svg.is_file());
    let render_stderr = String::from_utf8_lossy(&render_ok.stderr);
    assert!(
        !render_stderr.contains("\"mime_type\""),
        "JSON report must go to stdout, not stderr: {render_stderr}"
    );
    let rj: Value = serde_json::from_slice(&render_ok.stdout)?;
    assert_eq!(rj["format"], "svg");

    let render_quiet = run_cli(
        bin,
        &[
            "-q",
            "--workspace",
            ws_s,
            "render",
            golden_s,
            "--format",
            "svg",
            "--out",
            out_svg_s,
            "--yes",
            "--json",
        ],
    )?;
    assert!(render_quiet.status.success());
    assert!(render_quiet.stderr.is_empty());

    // 2. `render --json` without `--out` / `--out-dir` fails cleanly (exit 2).
    let render_no_out = run_cli(bin, &["render", golden_s, "--format", "svg", "--json"])?;
    assert_eq!(render_no_out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&render_no_out.stderr).contains("requires --out"));

    // 3. `generate --out out.p2a.json --yes` & `discover --out disc.p2a.json --yes` & `iac import --out cfn.p2a.json --yes` write JSON.
    let gen_json_path = ws.join("gen.p2a.json");
    let gen_res = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "generate",
            "Build a serverless API",
            "--provider",
            "mock",
            "--out",
            gen_json_path.to_str().ok_or("non-utf8")?,
            "--yes",
        ],
    )?;
    assert!(gen_res.status.success());
    let gen_doc: Value = serde_json::from_str(&fs::read_to_string(&gen_json_path)?)?;
    assert_eq!(gen_doc["schema_version"], 1);

    let disc_json_path = ws.join("disc.p2a.json");
    let disc_res = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "discover",
            "--target",
            "mock",
            "--out",
            disc_json_path.to_str().ok_or("non-utf8")?,
            "--yes",
            "--json",
        ],
    )?;
    assert!(disc_res.status.success());
    let disc_doc: Value = serde_json::from_str(&fs::read_to_string(&disc_json_path)?)?;
    assert_eq!(disc_doc["schema_version"], 1);

    let cfn_path = ws.join("cfn.yaml");
    fs::write(
        &cfn_path,
        "AWSTemplateFormatVersion: '2010-09-09'\nResources:\n  B:\n    Type: AWS::S3::Bucket\n",
    )?;
    let iac_json_path = ws.join("iac.p2a.json");
    let iac_res = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "iac",
            "import",
            cfn_path.to_str().ok_or("non-utf8")?,
            "--kind",
            "cloudformation",
            "--out",
            iac_json_path.to_str().ok_or("non-utf8")?,
            "--yes",
        ],
    )?;
    assert!(iac_res.status.success());
    let iac_doc: Value = serde_json::from_str(&fs::read_to_string(&iac_json_path)?)?;
    assert_eq!(iac_doc["schema_version"], 1);

    // 4. `sync propose --diagram ...` without `--json` prints human-readable summary.
    let tf_file = ws.join("main.tf");
    fs::write(
        &tf_file,
        "resource \"aws_s3_bucket\" \"b\" { bucket = \"x\" }\n",
    )?;
    let sync_prop_text = run_cli(
        bin,
        &[
            "sync",
            "propose",
            "--diagram",
            golden_s,
            "--source",
            tf_file.to_str().ok_or("non-utf8")?,
            "--kind",
            "terraform",
        ],
    )?;
    assert!(sync_prop_text.status.success());
    let spt = String::from_utf8_lossy(&sync_prop_text.stdout);
    assert!(spt.contains("Sync Proposal Preview"));

    // 5. `icons info --json` succeeds.
    let icons_info = run_cli(bin, &["icons", "info", "--json"])?;
    assert!(icons_info.status.success());
    let ii: Value = serde_json::from_slice(&icons_info.stdout)?;
    assert!(ii.get("asset_mode").is_some());

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c_p0_4_nontty_batch_sarif_tests() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_s = golden.to_str().ok_or("non-utf8 golden")?;
    let ws = temp_ws("cp0_4")?;
    let ws_s = ws.to_str().ok_or("non-utf8 ws")?;

    // 1. Non-TTY `generate` without `--yes` exits 4 with explicit non-interactive message.
    let gen_nontty = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "generate",
            "Build a serverless API",
            "--provider",
            "mock",
        ],
    )?;
    assert_eq!(gen_nontty.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&gen_nontty.stderr)
        .contains("requires explicit --yes in non-interactive mode"));

    // 2. `generate --dry-run` (without `--json`) emits canonical YAML to stdout.
    let gen_dry = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "generate",
            "Build a serverless API",
            "--provider",
            "mock",
            "--dry-run",
        ],
    )?;
    assert!(gen_dry.status.success());
    let dry_yaml = String::from_utf8_lossy(&gen_dry.stdout);
    assert!(dry_yaml.contains("schema_version: 1"));
    assert!(parse_yaml(&dry_yaml).is_ok());

    // 3. Single-file SARIF preserves relative directory path (`nested/dir/arch.p2a.yaml`).
    let nested_dir = ws.join("nested").join("dir");
    fs::create_dir_all(&nested_dir)?;
    let nested_doc = nested_dir.join("arch.p2a.yaml");
    fs::copy(&golden, &nested_doc)?;
    let sarif_out = Command::new(bin)
        .current_dir(&ws)
        .args(["review", "nested/dir/arch.p2a.yaml", "--format", "sarif"])
        .stdin(Stdio::null())
        .output()?;
    assert!(sarif_out.status.success());
    let sarif_json: Value = serde_json::from_slice(&sarif_out.stdout)?;
    let uri = sarif_json["runs"][0]["results"][0]["locations"][0]["physicalLocation"]
        ["artifactLocation"]["uri"]
        .as_str()
        .unwrap_or_default();
    assert_eq!(uri, "nested/dir/arch.p2a.yaml");

    // 4. Batch `--dir` skips unrelated symlinks while rejecting symlinked target `.p2a.yaml` / `.tf`.
    let batch_dir = ws.join("batch");
    fs::create_dir_all(&batch_dir)?;
    fs::copy(&golden, batch_dir.join("valid.p2a.yaml"))?;
    let iac_dir = ws.join("iac");
    fs::create_dir_all(&iac_dir)?;
    fs::write(
        iac_dir.join("main.tf"),
        "resource \"aws_s3_bucket\" \"ok\" { bucket = \"ok\" }\n",
    )?;
    let outside_txt = ws.join("outside.txt");
    fs::write(&outside_txt, "notes")?;

    #[cfg(unix)]
    let unrelated_sym_ok =
        std::os::unix::fs::symlink(&outside_txt, batch_dir.join("README_link.md")).is_ok()
            && std::os::unix::fs::symlink(&outside_txt, iac_dir.join("README_link.md")).is_ok();
    #[cfg(windows)]
    let unrelated_sym_ok =
        std::os::windows::fs::symlink_file(&outside_txt, batch_dir.join("README_link.md")).is_ok()
            && std::os::windows::fs::symlink_file(&outside_txt, iac_dir.join("README_link.md"))
                .is_ok();

    if unrelated_sym_ok {
        let rev_batch = run_cli(
            bin,
            &[
                "review",
                "--dir",
                batch_dir.to_str().ok_or("non-utf8")?,
                "--format",
                "json",
            ],
        )?;
        assert!(
            rev_batch.status.success(),
            "review --dir should skip unrelated symlink: {}",
            String::from_utf8_lossy(&rev_batch.stderr)
        );
        assert!(String::from_utf8_lossy(&rev_batch.stderr).contains("skipping symlink/reparse"));

        let iac_val = run_cli(
            bin,
            &[
                "iac",
                "validate",
                iac_dir.to_str().ok_or("non-utf8")?,
                "--json",
            ],
        )?;
        assert!(
            iac_val.status.success(),
            "iac validate should skip unrelated symlink: {}",
            String::from_utf8_lossy(&iac_val.stderr)
        );

        #[cfg(unix)]
        let target_sym_ok =
            std::os::unix::fs::symlink(&golden, batch_dir.join("evil.p2a.yaml")).is_ok();
        #[cfg(windows)]
        let target_sym_ok =
            std::os::windows::fs::symlink_file(&golden, batch_dir.join("evil.p2a.yaml")).is_ok();
        if target_sym_ok {
            let rev_bad = run_cli(
                bin,
                &[
                    "review",
                    "--dir",
                    batch_dir.to_str().ok_or("non-utf8")?,
                    "--format",
                    "json",
                ],
            )?;
            assert_eq!(rev_bad.status.code(), Some(2));
        }
    }

    let _ = golden_s;
    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c_p0_5_ci_release_cdk_tests() -> TestResult {
    let root = repo_root();

    let action_yml =
        fs::read_to_string(root.join(".github/actions/pr-architecture-review/action.yml"))?;
    assert!(action_yml.contains("--format svg --out \"$OUT_DIR/architecture.svg\" --yes"));
    assert!(action_yml.contains("<!-- prompt2aws-review-summary -->"));
    assert!(action_yml.contains("dir_path:"));
    assert!(action_yml.contains("waivers_path:"));
    assert!(action_yml.contains("fail_on:"));
    assert!(action_yml.contains("sarif_path:"));
    assert!(action_yml.contains("cli_version:"));

    let pr_mjs = fs::read_to_string(root.join("scripts/pr-review-comment.mjs"))?;
    assert!(pr_mjs.contains("<!-- prompt2aws-review-summary -->"));

    let release_yml = fs::read_to_string(root.join(".github/workflows/release.yml"))?;
    assert!(release_yml.contains("-p prompt2aws-server --features embed-web,aws-live,mcp-http"));
    assert!(release_yml.contains(
        "--features embed-web,aws-live,mcp-http --manifest-path apps/prompt2aws-server/Cargo.toml"
    ));

    let cargo_toml = fs::read_to_string(root.join("Cargo.toml"))?;
    assert!(cargo_toml.contains("[profile.release]"));
    assert!(cargo_toml.contains("lto = \"thin\""));
    assert!(cargo_toml.contains("codegen-units = 1"));
    assert!(cargo_toml.contains("strip = \"symbols\""));

    let ci_yml = fs::read_to_string(root.join(".github/workflows/ci.yml"))?;
    assert!(ci_yml.contains("cargo check -p p2a-export --no-default-features"));
    assert!(ci_yml.contains("cargo check -p p2a-catalog --no-default-features"));
    assert!(ci_yml.contains("generate-release-manifest.ps1 -CheckOnly"));
    assert!(ci_yml.contains("verify-aws-sandbox-readonly.contract.ps1"));

    let workflow_doc = fs::read_to_string(root.join("docs/ARCHITECTURE_GENERATION_WORKFLOW.md"))?;
    assert!(workflow_doc.contains("prompt2aws iac import path/to/terraform --kind terraform"));

    let readme = fs::read_to_string(root.join("README.md"))?;
    assert!(readme.contains("48"));
    assert!(readme.contains("40"));
    assert!(readme.contains("v9"));

    let mcp_readme = fs::read_to_string(root.join("integrations/mcp/README.md"))?;
    assert!(!mcp_readme.contains("and Desktop"));
    assert!(!mcp_readme.contains("Desktop prior"));
    assert!(mcp_readme.contains("48 Tools"));

    // Also ensure canonical document formatting on generated files in temp is clean.
    let doc = canonicalize_document(&parse_yaml(&fs::read_to_string(fixture_path(
        "fixtures/schema/aws-workload-discovery.p2a.yaml",
    ))?)?);
    assert_eq!(doc.schema_version, 1);

    Ok(())
}

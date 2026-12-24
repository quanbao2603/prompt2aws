//! Wave CM-3 end-to-end CLI integration tests (`C3-1`, `C3-2`, `C3-3`).
//!
//! Covers:
//! - `C3-1`: `open` loopback runtime descriptor validation, workspace hash verification,
//!   RFC 3986 percent-encoding, `liveness_unverified`, `--print-url`, `cli_argv`,
//!   `proposals list/show` handoff enrichment, and anti-SSRF/spoof rejection.
//! - `C3-2`: `policy init|show|check`, duplicate keys, traversal globs, `default_waivers_file`
//!   validation & expiry, `monthly_budget_advisory_mode: "advisory_only"` / `false`,
//!   `doctor` `checks.mcp_policy`, and `review`/`guardrails --use-workspace-policy`.
//! - `C3-3`: deterministic byte-for-byte `render --manifest` across SVG/PNG/Draw.io/ZIP and
//!   `icons status --verify-hash` detecting 1-byte tampering in `catalog.generated.json` & SVGs.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use p2a_application::{
    compute_workspace_id_hash, CreateTypedMcpProposalRequest, LoopbackRuntimeDescriptor,
    ProposalSubtype, RUNTIME_DESCRIPTOR_REL_PATH, WORKSPACE_POLICY_REL_PATH,
};
use p2a_catalog::compute_catalog_content_hash;
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::ApprovalActor;
use p2a_schema::catalog::{
    CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
};
use p2a_schema::{canonicalize_document, fingerprint_topology, parse_yaml, CatalogEntryKind};
use serde_json::Value;
use sha2::{Digest, Sha256};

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
    let dir = std::env::temp_dir().join(format!("p2a_cm3_{tag}_{}_{nanos}", std::process::id()));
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
    Ok(4_102_444_800)
}

fn write_runtime_descriptor(
    ws: &Path,
    port: u16,
) -> Result<LoopbackRuntimeDescriptor, Box<dyn Error>> {
    let canon_ws = fs::canonicalize(ws)?;
    let ws_hash = compute_workspace_id_hash(&canon_ws.to_string_lossy());
    let desc = LoopbackRuntimeDescriptor::new(
        ws_hash,
        4242,
        "srv-cm3-01".to_string(),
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
    Ok(desc)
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
            categories: 0,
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
    let json = serde_json::to_string_pretty(&catalog)?;
    fs::write(dir.join("catalog.generated.json"), json)?;
    Ok(())
}

#[test]
fn c3_1_server_handoff_open_proposals_and_anti_spoof_guards() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("c3_1")?;
    let ws_s = ws_str(&ws)?;

    // 1. Missing runtime descriptor -> `open --json` handles cleanly without creating DB/dirs
    let fresh_ws = ws.join("fresh_uninit");
    let fresh_s = ws_str(&fresh_ws)?;
    let missing_open = run_cli(
        bin,
        &[
            "--workspace",
            fresh_s,
            "open",
            "--doc",
            "demo",
            "--proposal",
            "p1",
            "--json",
        ],
    )?;
    assert!(
        missing_open.status.success(),
        "open missing descriptor failed: {}",
        String::from_utf8_lossy(&missing_open.stderr)
    );
    assert!(!fresh_ws.exists());
    let mj = parse_json(&missing_open.stdout)?;
    assert_eq!(mj["descriptor_present"], false);
    assert_eq!(mj["server_status"], "unknown");
    assert_eq!(mj["liveness_status"], "liveness_unverified");
    assert!(mj["web_canvas_url"].is_null());
    assert_eq!(
        mj["cli_argv"],
        serde_json::json!(["prompt2aws", "proposals", "show", "p1", "--doc", "demo"])
    );

    // `--print-url` with missing descriptor fails with exit 2 and valid JSON error envelope
    let print_missing = run_cli(
        bin,
        &[
            "--workspace",
            fresh_s,
            "--error-format",
            "json",
            "open",
            "--doc",
            "demo",
            "--print-url",
        ],
    )?;
    assert_eq!(print_missing.status.code(), Some(2));
    assert!(print_missing.stdout.is_empty());
    let err_env = parse_json(&print_missing.stderr)?;
    assert_eq!(err_env["exit_code"], 2);
    assert_eq!(err_env["error_code"], "RUNTIME_DESCRIPTOR_MISSING");

    // 2. Valid mock descriptor -> RFC 3986 percent-encoding + liveness_unverified + --print-url
    write_runtime_descriptor(&ws, 47831)?;
    let ok_open = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "open",
            "--doc",
            "doc/a b&x=1",
            "--proposal",
            "prop#1",
            "--json",
        ],
    )?;
    assert!(
        ok_open.status.success(),
        "open valid descriptor failed: {}",
        String::from_utf8_lossy(&ok_open.stderr)
    );
    let oj = parse_json(&ok_open.stdout)?;
    assert_eq!(oj["descriptor_present"], true);
    assert_eq!(oj["server_status"], "descriptor_present");
    assert_eq!(oj["liveness_status"], "liveness_unverified");
    assert_eq!(
        oj["web_canvas_url"],
        "http://127.0.0.1:47831/#doc=doc%2Fa%20b%26x%3D1&proposal=prop%231"
    );
    assert_eq!(
        oj["cli_argv"],
        serde_json::json!([
            "prompt2aws",
            "proposals",
            "show",
            "prop#1",
            "--doc",
            "doc/a b&x=1"
        ])
    );

    let raw_url = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "open",
            "--doc",
            "doc/a b&x=1",
            "--print-url",
        ],
    )?;
    assert!(raw_url.status.success());
    assert_eq!(
        String::from_utf8_lossy(&raw_url.stdout).trim(),
        "http://127.0.0.1:47831/#doc=doc%2Fa%20b%26x%3D1"
    );

    // Reject secret in --doc ID cleanly
    let secret_id = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--error-format",
            "json",
            "open",
            "--doc",
            "sk-proj-SecretValue1234567890",
        ],
    )?;
    assert_eq!(secret_id.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&secret_id.stderr).contains("SecretValue1234567890"));
    assert_eq!(
        parse_json(&secret_id.stderr)?["error_code"],
        "INVALID_HANDOFF_ID"
    );

    // 3. Seed workspace DB doc + proposal -> verify `proposals list --json` & `proposals show --json` handoff
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let db_path = ws.join(".prompt2aws").join("prompt2aws.sqlite");
    {
        let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
            workspace_dir: ws.clone(),
            db_path,
            ..Default::default()
        }))?;
        let mut doc = parse_yaml(&fs::read_to_string(&golden)?)?;
        doc.meta.id = "demo".to_string();
        doc.document_revision = 0;
        let now = now_secs()?;
        container.services.document_commands().save_document(
            None,
            &doc,
            &ApprovalActor::CliUser,
            "seed doc",
            None,
            now,
        )?;
        let fp = fingerprint_topology(&doc)?;
        let mut patched = doc.clone();
        patched.meta.title = "Patched Demo".to_string();
        container
            .services
            .proposal_workflow()
            .dispatch()
            .create_signed_typed_mcp_proposal(CreateTypedMcpProposalRequest {
                proposal_id: "p1".to_string(),
                document_id: "demo".to_string(),
                subtype: ProposalSubtype::TopologyPatch,
                is_pre_document_draft: false,
                base_document_revision: 0,
                base_topology_fingerprint: fp,
                proposer_actor: ApprovalActor::McpAgent {
                    client: "claude".to_string(),
                },
                proposed_document: patched,
                diff: serde_json::json!({ "patch_summary": "Update title" }),
                approval_binding: None,
                engine_version: "0.1.0".to_string(),
                created_at_epoch_secs: now,
                ttl_secs: 900,
            })?;
    }

    let prop_list = run_cli(bin, &["--workspace", ws_s, "proposals", "list", "--json"])?;
    assert!(prop_list.status.success());
    let plj = parse_json(&prop_list.stdout)?;
    assert_eq!(plj["handoff"]["liveness_status"], "liveness_unverified");
    assert_eq!(
        plj["handoff"]["items"][0]["web_canvas_url"],
        "http://127.0.0.1:47831/#doc=demo&proposal=p1"
    );
    assert_eq!(
        plj["handoff"]["items"][0]["cli_argv"],
        serde_json::json!(["prompt2aws", "proposals", "show", "p1", "--doc", "demo"])
    );

    let prop_show = run_cli(
        bin,
        &["--workspace", ws_s, "proposals", "show", "p1", "--json"],
    )?;
    assert!(prop_show.status.success());
    let psj = parse_json(&prop_show.stdout)?;
    assert_eq!(psj["handoff"]["liveness_status"], "liveness_unverified");
    assert_eq!(
        psj["handoff"]["web_canvas_url"],
        "http://127.0.0.1:47831/#doc=demo&proposal=p1"
    );

    // 4. Anti-SSRF / spoof / unknown-field / workspace-mismatch rejections
    let desc_path = ws.join(RUNTIME_DESCRIPTOR_REL_PATH);
    let canon_ws = fs::canonicalize(&ws)?;
    let ws_hash = compute_workspace_id_hash(&canon_ws.to_string_lossy());
    let spoof_ip_json = serde_json::json!({
        "schema_version": 1,
        "workspace_id": ws_hash,
        "pid": 4242,
        "instance_id": "srv-1",
        "host": "192.168.1.50",
        "port": 47831,
        "web_url": "http://192.168.1.50:47831",
        "mcp_http_enabled": false,
        "started_at_epoch_secs": 1700000000
    });
    fs::write(&desc_path, serde_json::to_string_pretty(&spoof_ip_json)?)?;
    let spoof_out = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--error-format",
            "json",
            "open",
            "--doc",
            "demo",
            "--proposal",
            "p1",
        ],
    )?;
    assert_eq!(spoof_out.status.code(), Some(2));
    assert_eq!(
        parse_json(&spoof_out.stderr)?["error_code"],
        "RUNTIME_DESCRIPTOR_HOST_REJECTED"
    );

    // `proposals show` NEVER surfaces a spoofed URL either
    let show_spoof = run_cli(
        bin,
        &["--workspace", ws_s, "proposals", "show", "p1", "--json"],
    )?;
    assert!(show_spoof.status.success());
    let ssj = parse_json(&show_spoof.stdout)?;
    assert_eq!(ssj["handoff"]["server_status"], "invalid_descriptor");
    assert!(ssj["handoff"]["web_canvas_url"].is_null());

    // Token field smuggling rejected
    let token_smuggle = serde_json::json!({
        "schema_version": 1,
        "workspace_id": ws_hash,
        "pid": 4242,
        "instance_id": "srv-1",
        "host": "127.0.0.1",
        "port": 47831,
        "web_url": "http://127.0.0.1:47831",
        "mcp_http_enabled": true,
        "started_at_epoch_secs": 1700000000,
        "mcp_http_token": "leaked-token"
    });
    fs::write(&desc_path, serde_json::to_string_pretty(&token_smuggle)?)?;
    let tok_out = run_cli(bin, &["--workspace", ws_s, "open", "--json"])?;
    assert_eq!(tok_out.status.code(), Some(2));

    // Workspace mismatch rejected
    let other_ws_hash = compute_workspace_id_hash("/other/workspace/path");
    let wrong_ws = LoopbackRuntimeDescriptor::new(
        other_ws_hash,
        4242,
        "srv-1".to_string(),
        "127.0.0.1".to_string(),
        47831,
        false,
        now_secs()?,
    )?;
    fs::write(&desc_path, wrong_ws.to_pretty_json()?)?;
    let mismatch_out = run_cli(
        bin,
        &["--workspace", ws_s, "--error-format", "json", "open"],
    )?;
    assert_eq!(mismatch_out.status.code(), Some(2));
    assert_eq!(
        parse_json(&mismatch_out.stderr)?["error_code"],
        "RUNTIME_DESCRIPTOR_WORKSPACE_MISMATCH"
    );

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c3_2_workspace_policy_init_check_doctor_and_use_workspace_policy() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_s = ws_str(&golden)?;
    let ws = temp_ws("c3_2")?;
    let ws_s = ws_str(&ws)?;

    // 1. `--use-workspace-policy` fails closed when `.prompt2aws/mcp-policy.yaml` is missing
    let missing_pol_rev = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--error-format",
            "json",
            "review",
            golden_s,
            "--use-workspace-policy",
        ],
    )?;
    assert_eq!(missing_pol_rev.status.code(), Some(2));
    assert_eq!(
        parse_json(&missing_pol_rev.stderr)?["error_code"],
        "WORKSPACE_POLICY_MISSING"
    );

    // 2. `policy init --preset strict-readonly --json` creates valid local policy
    let init_ro = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "policy",
            "init",
            "--preset",
            "strict-readonly",
            "--json",
        ],
    )?;
    assert!(
        init_ro.status.success(),
        "policy init failed: {}",
        String::from_utf8_lossy(&init_ro.stderr)
    );
    let irj = parse_json(&init_ro.stdout)?;
    assert_eq!(irj["preset"], "strict-readonly");
    assert_eq!(irj["local_only"], true);
    assert_eq!(irj["monthly_budget_advisory_mode"], "advisory_only");
    assert_eq!(irj["monthly_budget_enforced"], false);
    assert!(ws.join(WORKSPACE_POLICY_REL_PATH).is_file());

    // Re-running without `--force`/`--yes` exits 4 and preserves existing policy
    let no_force = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "policy",
            "init",
            "--preset",
            "ci-balanced",
        ],
    )?;
    assert_eq!(no_force.status.code(), Some(4));
    assert!(
        fs::read_to_string(ws.join(WORKSPACE_POLICY_REL_PATH))?.contains("enforce_read_only: true")
    );

    // `--force` overwrites cleanly
    let force_bal = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "policy",
            "init",
            "--preset",
            "ci-balanced",
            "--force",
            "--json",
        ],
    )?;
    assert!(force_bal.status.success());
    assert_eq!(parse_json(&force_bal.stdout)?["preset"], "ci-balanced");

    let show_ok = run_cli(bin, &["--workspace", ws_s, "policy", "show", "--json"])?;
    assert!(show_ok.status.success());
    let shj = parse_json(&show_ok.stdout)?;
    assert_eq!(shj["configured"], true);
    assert_eq!(shj["monthly_budget_advisory_mode"], "advisory_only");
    assert_eq!(shj["monthly_budget_enforced"], false);

    let check_ok = run_cli(bin, &["--workspace", ws_s, "policy", "check", "--json"])?;
    assert!(check_ok.status.success());
    let ckj = parse_json(&check_ok.stdout)?;
    assert_eq!(ckj["valid"], true);
    assert_eq!(ckj["monthly_budget_advisory_mode"], "advisory_only");
    assert_eq!(ckj["monthly_budget_enforced"], false);

    // 3. Reject traversal globs, duplicate YAML keys, unknown tools (exit 1 on `policy check`)
    let policy_file = ws.join(WORKSPACE_POLICY_REL_PATH);
    for bad_yaml in [
        "schema_version: 1\nmcp:\n  allowed_export_globs: [\"../outside/*\"]\n",
        "schema_version: 1\nschema_version: 1\n",
        "schema_version: 1\nmcp:\n  enforce_read_only: true\n  enforce_read_only: false\n",
        "schema_version: 1\nmcp:\n  denied_tools: [p2a_self_approve]\n",
        "schema_version: 1\ngovernance:\n  default_waivers_file: missing-waivers.yaml\n",
    ] {
        fs::write(&policy_file, bad_yaml)?;
        let bad_chk = run_cli(bin, &["--workspace", ws_s, "policy", "check", "--json"])?;
        assert_eq!(
            bad_chk.status.code(),
            Some(1),
            "expected exit 1 for:\n{bad_yaml}"
        );
        let bcj = parse_json(&bad_chk.stdout)?;
        assert_eq!(bcj["valid"], false);
        assert_eq!(bcj["monthly_budget_advisory_mode"], "advisory_only");
        assert_eq!(bcj["monthly_budget_enforced"], false);
    }

    // 4. Valid policy + `default_waivers_file` + advisory `monthly_budget_usd` + `doctor` + `--use-workspace-policy`
    let base_rev = run_cli(
        bin,
        &["review", golden_s, "--budget", "10", "--format", "json"],
    )?;
    assert!(base_rev.status.success());
    let base_json = parse_json(&base_rev.stdout)?;
    let now = now_secs()?;
    let waivers: Vec<Value> = base_json["review"]["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|f| f["status"] == "open")
        .enumerate()
        .map(|(i, f)| {
            serde_json::json!({
                "waiver_id": format!("w-cm3-{i}"),
                "finding_id": f["finding_id"],
                "reason": "Policy waiver test",
                "owner": "secops",
                "created_at_epoch_secs": now.saturating_sub(60),
                "expires_at_epoch_secs": now.saturating_add(3600),
                "approved_by": "lead",
                "source_revision": 1
            })
        })
        .collect();
    let rel_waivers = ".prompt2aws/waivers.json";
    fs::write(
        ws.join(rel_waivers),
        serde_json::to_string_pretty(&waivers)?,
    )?;

    let policy_with_waivers = format!(
        "schema_version: 1\n\
         mcp:\n  enforce_read_only: true\n\
         governance:\n  default_waivers_file: {rel_waivers}\n  monthly_budget_usd: 10.0\n  fail_on: high\n  fail_on_expired_waivers: true\n"
    );
    fs::write(&policy_file, &policy_with_waivers)?;

    let check_waived = run_cli(bin, &["--workspace", ws_s, "policy", "check", "--json"])?;
    assert!(
        check_waived.status.success(),
        "policy check failed: {}",
        String::from_utf8_lossy(&check_waived.stderr)
    );
    let cwj = parse_json(&check_waived.stdout)?;
    assert_eq!(cwj["valid"], true);
    assert_eq!(cwj["waivers_file_status"], "valid");
    assert_eq!(cwj["monthly_budget_advisory_mode"], "advisory_only");
    assert_eq!(cwj["monthly_budget_enforced"], false);

    // `doctor --json` + text check
    let doc_json_out = run_cli(bin, &["--workspace", ws_s, "doctor", "--json"])?;
    assert!(doc_json_out.status.success());
    let dj = parse_json(&doc_json_out.stdout)?;
    assert_eq!(dj["subprocesses_executed"], 0);
    assert_eq!(dj["checks"]["mcp_policy"]["configured"], true);
    assert_eq!(dj["checks"]["mcp_policy"]["valid"], true);
    assert_eq!(dj["checks"]["mcp_policy"]["waivers_file_status"], "valid");
    assert_eq!(
        dj["checks"]["mcp_policy"]["monthly_budget_advisory_mode"],
        "advisory_only"
    );
    assert_eq!(dj["checks"]["mcp_policy"]["monthly_budget_enforced"], false);

    let doc_text_out = run_cli(bin, &["--workspace", ws_s, "doctor"])?;
    assert!(doc_text_out.status.success());
    let dt = String::from_utf8_lossy(&doc_text_out.stdout);
    assert!(dt.contains("mcp policy:"));
    assert!(dt.contains("budget_mode=advisory_only"));

    // `review --use-workspace-policy` enforces policy ceiling (`--fail-on none`/`critical` rejected)
    let downgrade_fail = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--error-format",
            "json",
            "review",
            golden_s,
            "--use-workspace-policy",
            "--fail-on",
            "critical",
        ],
    )?;
    assert_eq!(downgrade_fail.status.code(), Some(2));
    assert_eq!(
        parse_json(&downgrade_fail.stderr)?["error_code"],
        "POLICY_FAIL_ON_DOWNGRADE"
    );

    // `--waivers` cannot override `governance.default_waivers_file`
    let override_waivers = ws.join("extra_waivers.json");
    fs::write(&override_waivers, "[]")?;
    let override_err = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "--error-format",
            "json",
            "guardrails",
            golden_s,
            "--use-workspace-policy",
            "--waivers",
            ws_str(&override_waivers)?,
        ],
    )?;
    assert_eq!(override_err.status.code(), Some(2));
    assert_eq!(
        parse_json(&override_err.stderr)?["error_code"],
        "POLICY_WAIVERS_OVERRIDE_FORBIDDEN"
    );

    // Active waivers from policy allow `review` & `guardrails` to pass even with `--budget 10`
    let rev_pass = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "review",
            golden_s,
            "--budget",
            "10",
            "--use-workspace-policy",
            "--format",
            "json",
        ],
    )?;
    assert!(
        rev_pass.status.success(),
        "review --use-workspace-policy failed: {}",
        String::from_utf8_lossy(&rev_pass.stderr)
    );
    let gr_pass = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "guardrails",
            golden_s,
            "--budget",
            "10",
            "--use-workspace-policy",
            "--json",
        ],
    )?;
    assert!(
        gr_pass.status.success(),
        "guardrails --use-workspace-policy failed: {}",
        String::from_utf8_lossy(&gr_pass.stderr)
    );

    // Expired waivers in policy `default_waivers_file` block both `policy check` and `review --use-workspace-policy`
    let expired_waivers = serde_json::json!([{
        "waiver_id": "w-exp-1",
        "finding_id": waivers[0]["finding_id"],
        "reason": "Expired test waiver",
        "owner": "secops",
        "created_at_epoch_secs": 1_700_000_000,
        "expires_at_epoch_secs": 1_700_000_600,
        "approved_by": "lead",
        "source_revision": 1
    }]);
    fs::write(
        ws.join(rel_waivers),
        serde_json::to_string_pretty(&expired_waivers)?,
    )?;
    let exp_chk = run_cli(bin, &["--workspace", ws_s, "policy", "check", "--json"])?;
    assert_eq!(exp_chk.status.code(), Some(1));
    let exp_rev = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "review",
            golden_s,
            "--budget",
            "10",
            "--use-workspace-policy",
        ],
    )?;
    assert_eq!(exp_rev.status.code(), Some(1));

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

#[test]
fn c3_3_render_manifest_reproducible_and_icons_status_verify_hash() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let golden_s = ws_str(&golden)?;
    let ws = temp_ws("c3_3")?;
    let ws_s = ws_str(&ws)?;

    // 1. `render --format svg --out a.svg --manifest a.manifest.json` run twice -> byte-for-byte identical
    let out_svg = ws.join("a.svg");
    let out_manifest_1 = ws.join("a.manifest.json");
    let out_manifest_2 = ws.join("a2.manifest.json");
    let r1 = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "render",
            golden_s,
            "--format",
            "svg",
            "--out",
            ws_str(&out_svg)?,
            "--manifest",
            ws_str(&out_manifest_1)?,
            "--yes",
        ],
    )?;
    assert!(
        r1.status.success(),
        "render --manifest 1 failed: {}",
        String::from_utf8_lossy(&r1.stderr)
    );
    let r2 = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "render",
            golden_s,
            "--format",
            "svg",
            "--out",
            ws_str(&out_svg)?,
            "--manifest",
            ws_str(&out_manifest_2)?,
            "--yes",
        ],
    )?;
    assert!(r2.status.success());

    let m1_bytes = fs::read(&out_manifest_1)?;
    let m2_bytes = fs::read(&out_manifest_2)?;
    assert_eq!(
        m1_bytes, m2_bytes,
        "manifests must be byte-for-byte identical"
    );

    let svg_bytes = fs::read(&out_svg)?;
    let expected_svg_sha = format!("sha256:{}", hex::encode(Sha256::digest(&svg_bytes)));
    let mj = parse_json(&m1_bytes)?;
    assert_eq!(mj["schema_version"], 1);
    assert_eq!(mj["format"], "svg");
    assert_eq!(mj["theme"], "aws_official");
    assert_eq!(mj["edge_routing"], "orthogonal");
    assert_eq!(mj["artifact_sha256"], expected_svg_sha);
    assert_eq!(mj["artifact_bytes"], svg_bytes.len());
    assert!(mj["catalog_content_hash"]
        .as_str()
        .is_some_and(|h| h.starts_with("sha256:")));
    assert!(mj["topology_fingerprint"]
        .as_str()
        .is_some_and(|h| h.starts_with("sha256:")));
    assert!(mj["full_fingerprint"]
        .as_str()
        .is_some_and(|h| h.starts_with("sha256:")));

    // Existing `--manifest` without `--yes` must exit 4
    let no_yes_manifest = run_cli(
        bin,
        &[
            "--workspace",
            ws_s,
            "render",
            golden_s,
            "--format",
            "svg",
            "--manifest",
            ws_str(&out_manifest_1)?,
        ],
    )?;
    assert_eq!(no_yes_manifest.status.code(), Some(4));

    // Reproducible ZIP bundle manifest across two invocations
    let doc = parse_yaml(&fs::read_to_string(&golden)?)?;
    let mut mp = doc.clone();
    let mut p2 = doc.pages[0].clone();
    p2.id = "page_2".to_string();
    p2.name = "Page 2".to_string();
    mp.pages.push(p2);
    let mp_path = ws.join("two.p2a.yaml");
    fs::write(
        &mp_path,
        p2a_schema::to_canonical_yaml(&canonicalize_document(&mp))?,
    )?;
    let zip_1 = ws.join("b1.zip");
    let zip_m1 = ws.join("b1.manifest.json");
    let zip_2 = ws.join("b2.zip");
    let zip_m2 = ws.join("b2.manifest.json");
    for (zp, mp_out) in [(&zip_1, &zip_m1), (&zip_2, &zip_m2)] {
        let out = run_cli(
            bin,
            &[
                "--workspace",
                ws_s,
                "render",
                ws_str(&mp_path)?,
                "--format",
                "svg-zip",
                "--out",
                ws_str(zp)?,
                "--manifest",
                ws_str(mp_out)?,
                "--yes",
            ],
        )?;
        assert!(
            out.status.success(),
            "svg-zip manifest failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(fs::read(&zip_1)?, fs::read(&zip_2)?);
    assert_eq!(fs::read(&zip_m1)?, fs::read(&zip_m2)?);

    // 2. `icons status --verify-hash` on embedded & verified local cache + 1-byte tamper detection
    let cat_dir = ws.join("mock_catalog");
    build_verified_mock_catalog(&cat_dir)?;
    let cat_s = ws_str(&cat_dir)?;

    let ok_cat = run_cli(
        bin,
        &[
            "--catalog",
            cat_s,
            "icons",
            "status",
            "--verify-hash",
            "--json",
        ],
    )?;
    assert!(
        ok_cat.status.success(),
        "icons status --verify-hash failed: {}",
        String::from_utf8_lossy(&ok_cat.stderr)
    );
    let ocj = parse_json(&ok_cat.stdout)?;
    assert_eq!(ocj["verified"], true);
    assert_eq!(ocj["hash_matches"], true);
    assert_eq!(ocj["asset_mode"], "with-assets");
    assert_eq!(ocj["svg_assets_checked"], 1);

    // Also via `P2A_CACHE_DIR`
    let cache_ok = Command::new(bin)
        .env("P2A_CACHE_DIR", &cat_dir)
        .args(["icons", "status", "--verify-hash", "--json"])
        .stdin(Stdio::null())
        .output()?;
    assert!(cache_ok.status.success());
    assert_eq!(parse_json(&cache_ok.stdout)?["verified"], true);

    // Embedded fallback check (point P2A_CACHE_DIR at empty dir)
    let empty_cache = ws.join("empty_cache");
    fs::create_dir_all(&empty_cache)?;
    let emb_ok = Command::new(bin)
        .env("P2A_CACHE_DIR", &empty_cache)
        .args(["icons", "status", "--verify-hash", "--json"])
        .stdin(Stdio::null())
        .output()?;
    assert!(emb_ok.status.success());
    let ej = parse_json(&emb_ok.stdout)?;
    assert_eq!(ej["source_kind"], "embedded");
    assert_eq!(ej["verified"], true);

    // Tamper 1 byte in `catalog.generated.json` -> exit 1 (`CATALOG_HASH_MISMATCH`)
    let cat_json_path = cat_dir.join("catalog.generated.json");
    let orig_cat_json = fs::read_to_string(&cat_json_path)?;
    let tampered_cat_json = orig_cat_json.replacen("Amazon EC2", "Amazon EC3", 1);
    assert_ne!(orig_cat_json, tampered_cat_json);
    fs::write(&cat_json_path, &tampered_cat_json)?;

    let bad_cat_json = run_cli(
        bin,
        &[
            "--catalog",
            cat_s,
            "icons",
            "status",
            "--verify-hash",
            "--json",
        ],
    )?;
    assert_eq!(bad_cat_json.status.code(), Some(1));
    let bcj = parse_json(&bad_cat_json.stdout)?;
    assert_eq!(bcj["verified"], false);
    assert_eq!(bcj["error_code"], "CATALOG_HASH_MISMATCH");

    // Also via `P2A_CACHE_DIR` + `--error-format json`
    let bad_cache_env = Command::new(bin)
        .env("P2A_CACHE_DIR", &cat_dir)
        .args(["--error-format", "json", "icons", "status", "--verify-hash"])
        .stdin(Stdio::null())
        .output()?;
    assert_eq!(bad_cache_env.status.code(), Some(1));
    assert_eq!(
        parse_json(&bad_cache_env.stderr)?["error_code"],
        "CATALOG_HASH_MISMATCH"
    );

    // Restore `catalog.generated.json` and tamper 1 byte in the `.svg` asset -> exit 1
    fs::write(&cat_json_path, &orig_cat_json)?;
    let svg_path = cat_dir
        .join("icons")
        .join("services")
        .join("compute")
        .join("amazon-ec2.svg");
    let orig_svg = fs::read(&svg_path)?;
    fs::write(
        &svg_path,
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\"><rect width=\"65\" height=\"64\"/></svg>",
    )?;
    let bad_svg = run_cli(
        bin,
        &[
            "--catalog",
            cat_s,
            "icons",
            "status",
            "--verify-hash",
            "--json",
        ],
    )?;
    assert_eq!(bad_svg.status.code(), Some(1));
    assert_eq!(parse_json(&bad_svg.stdout)?["verified"], false);
    fs::write(&svg_path, &orig_svg)?;

    let _ = fs::remove_dir_all(&ws);
    Ok(())
}

//! `CLI-5` integration tests for `price`, `terraform`, `simulate`, `review` (SARIF 2.1.0 & `--autofix`),
//! `sync` (`diff --fail-on-drift`, `propose --doc`, `apply`, `DriftPolicyArg`, non-TF exit 2),
//! and `format` (`--check` exit 1, `--in-place` exit 2 on `--doc`/`-`).

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use p2a_schema::{canonicalize_document, parse_yaml, to_canonical_yaml};
use serde_json::Value;

fn temp_ws(tag: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_cli5_{tag}_{nanos}"));
    let _ = fs::create_dir_all(&dir);
    dir
}

#[test]
fn cli5_price_terraform_simulate_and_format() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("price_tf_sim_fmt");

    // Create a 2-page canonical document from `ha_three_tier` + `blank`
    let ha_out = Command::new(bin)
        .args(["init", "--sample", "ha_three_tier", "--id", "ha-doc"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(ha_out.status.success());
    let mut ha_doc = parse_yaml(&String::from_utf8_lossy(&ha_out.stdout))
        .ok()
        .unwrap_or_else(|| unreachable!());
    let first_node_id = ha_doc.pages[0].topology.nodes[0].id.clone();
    let mut p2 = ha_doc.pages[0].clone();
    p2.id = "page_dr".to_string();
    p2.name = "DR Page".to_string();
    ha_doc.pages.push(p2);
    ha_doc = canonicalize_document(&ha_doc);

    let ha_path = ws.join("ha.p2a.yaml");
    let ha_yaml = to_canonical_yaml(&ha_doc)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fs::write(&ha_path, &ha_yaml).is_ok());

    let blank_out = Command::new(bin)
        .args(["init", "--sample", "blank", "--id", "blank-doc"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(blank_out.status.success());
    let blank_path = ws.join("blank.p2a.yaml");
    assert!(fs::write(&blank_path, &blank_out.stdout).is_ok());

    // 1. `price --page` & `--what-if` & `--compare` (zero baseline -> delta_pct == 0.0)
    let p_page = Command::new(bin)
        .args(["price"])
        .arg(&ha_path)
        .args(["--page", "page_dr", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(p_page.status.success());
    let p_page_json: Value = serde_json::from_slice(&p_page.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let base_est = p_page_json["total_monthly_usd_est"].as_f64().unwrap_or(0.0);

    let p_whatif = Command::new(bin)
        .args(["price"])
        .arg(&ha_path)
        .args([
            "--page",
            "page_dr",
            "--what-if",
            &format!("{first_node_id}=qty:3"),
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(p_whatif.status.success());
    let p_wi_json: Value = serde_json::from_slice(&p_whatif.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(p_wi_json["total_monthly_usd_est"].as_f64().unwrap_or(0.0) >= base_est);

    // Colon `<node_id>[:sku][:qty]` syntax succeeds, and `qty > 10_000` exits `2`.
    let p_whatif_colon = Command::new(bin)
        .args(["price"])
        .arg(&ha_path)
        .args([
            "--page",
            "page_dr",
            "--what-if",
            &format!("{first_node_id}::3"),
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(p_whatif_colon.status.success());

    let p_whatif_over = Command::new(bin)
        .args(["price"])
        .arg(&ha_path)
        .args(["--what-if", &format!("{first_node_id}::10001"), "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(p_whatif_over.status.code(), Some(2));

    let p_cmp = Command::new(bin)
        .args(["price"])
        .arg(&blank_path)
        .args(["--compare"])
        .arg(&ha_path)
        .arg("--json")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(p_cmp.status.success());
    let cmp_json: Value = serde_json::from_slice(&p_cmp.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cmp_json["percentage_delta"].as_f64(), Some(0.0));

    // `--online` now accepts `--page` / `--what-if` (Wave P2); must not fail with a Clap argument usage error.
    let p_online_page = Command::new(bin)
        .args(["price"])
        .arg(&ha_path)
        .args(["--online", "--page", "nonexistent_page_wave_p2"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let stderr_page = String::from_utf8_lossy(&p_online_page.stderr);
    assert!(
        !stderr_page.contains("unexpected argument"),
        "--online --page must be accepted by CLI parser, got: {stderr_page}"
    );
    assert_eq!(p_online_page.status.code(), Some(2));

    // 2. `terraform --page` & `--strict-aws` and `simulate --page`
    let tf_out = Command::new(bin)
        .args(["terraform"])
        .arg(&ha_path)
        .args([
            "--page",
            "page_dr",
            "--strict-aws",
            "--dry-run",
            "--json-report",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        tf_out.status.success(),
        "terraform failed: {}",
        String::from_utf8_lossy(&tf_out.stderr)
    );

    let sim_out = Command::new(bin)
        .args(["simulate"])
        .arg(&ha_path)
        .args(["--page", "page_dr", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        sim_out.status.success(),
        "simulate failed: {}",
        String::from_utf8_lossy(&sim_out.stderr)
    );

    // 3. `format --check` (exit 1 on non-canonical whitespace) & `--in-place --yes`
    let unformatted = format!("\n{ha_yaml}\n");
    assert!(fs::write(&ha_path, unformatted).is_ok());

    let fmt_check_fail = Command::new(bin)
        .args(["format"])
        .arg(&ha_path)
        .arg("--check")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fmt_check_fail.status.code(), Some(1));

    let fmt_inplace_no_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["format"])
        .arg(&ha_path)
        .arg("--in-place")
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fmt_inplace_no_yes.status.code(), Some(4));

    let fmt_inplace_ok = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["format"])
        .arg(&ha_path)
        .args(["--in-place", "--yes"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fmt_inplace_ok.status.success());

    let fmt_check_pass = Command::new(bin)
        .args(["format"])
        .arg(&ha_path)
        .arg("--check")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fmt_check_pass.status.success());

    // `--in-place` rejects `--doc` and `-` with exit 2.
    let fmt_in_place_stdin = Command::new(bin)
        .args(["format", "-", "--in-place"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fmt_in_place_stdin.status.code(), Some(2));
    let fmt_in_place_doc = Command::new(bin)
        .args(["format", "--doc", "ha-doc", "--in-place"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fmt_in_place_doc.status.code(), Some(2));

    // `format - --check` compares raw stdin against canonical formatting (`exit 1` when unformatted, `0` when canonical).
    let mut stdin_unformatted = Command::new(bin)
        .args(["format", "-", "--check"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut stdin) = stdin_unformatted.stdin.take() {
        assert!(write!(stdin, "\n{ha_yaml}\n").is_ok());
    }
    let stdin_fail = stdin_unformatted
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stdin_fail.status.code(), Some(1));

    let mut stdin_canonical = Command::new(bin)
        .args(["format", "-", "--check"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut stdin) = stdin_canonical.stdin.take() {
        assert!(write!(stdin, "{ha_yaml}").is_ok());
    }
    let stdin_ok = stdin_canonical
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(stdin_ok.status.success());

    let _ = fs::remove_dir_all(&ws);
}

#[test]
fn cli5_review_sarif_autofix_and_sync_workflow() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("review_sync");

    // Push `ha_three_tier` into workspace DB (`sync-doc`) and also save a copy on disk
    let create_doc = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "sync-doc",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(create_doc.status.success());

    let pull_doc = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "pull", "sync-doc"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(pull_doc.status.success());
    let doc_path = ws.join("sync-doc.p2a.yaml");
    assert!(fs::write(&doc_path, &pull_doc.stdout).is_ok());

    // 1. `review --format sarif` emits SARIF 2.1.0
    let sarif_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["review", "--doc", "sync-doc", "--format", "sarif"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        sarif_out.status.success(),
        "sarif failed: {}",
        String::from_utf8_lossy(&sarif_out.stderr)
    );
    let sarif: Value = serde_json::from_slice(&sarif_out.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(sarif["version"], "2.1.0");
    assert!(sarif["runs"][0]["tool"]["driver"]["rules"]
        .as_array()
        .is_some_and(|r| !r.is_empty()));

    // Find an autofixable finding if present and test preview + `--apply`
    if let Some(autofix_id) = sarif["runs"][0]["results"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|r| r["properties"]["autofix_available"] == Value::Bool(true))
        })
        .and_then(|r| r["properties"]["finding_id"].as_str())
    {
        let preview = Command::new(bin)
            .args(["--workspace"])
            .arg(&ws)
            .args(["review", "--doc", "sync-doc", "--autofix", autofix_id])
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(preview.status.success());
        let prev_json: Value = serde_json::from_slice(&preview.stdout)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(prev_json["committed"], false);

        let no_yes = Command::new(bin)
            .args(["--workspace"])
            .arg(&ws)
            .args([
                "review",
                "--doc",
                "sync-doc",
                "--autofix",
                autofix_id,
                "--apply",
            ])
            .stdin(Stdio::null())
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(no_yes.status.code(), Some(4));

        let applied = Command::new(bin)
            .args(["--workspace"])
            .arg(&ws)
            .args([
                "review",
                "--doc",
                "sync-doc",
                "--autofix",
                autofix_id,
                "--apply",
                "--yes",
            ])
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(
            applied.status.success(),
            "autofix apply failed: {}",
            String::from_utf8_lossy(&applied.stderr)
        );
    }

    // 2. Write a differing Terraform `.tf` file inside workspace to exercise `sync diff` / `propose` / `apply`
    let tf_file = ws.join("infra.tf");
    assert!(fs::write(
        &tf_file,
        "resource \"aws_s3_bucket\" \"drift_bucket\" {\n  bucket = \"drift-bucket-123\"\n}\n"
    )
    .is_ok());

    let diff_fail = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "diff", "--doc", "sync-doc", "--source"])
        .arg(&tf_file)
        .args(["--fail-on-drift", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(diff_fail.status.code(), Some(1));

    // Non-Terraform `sync propose --doc` returns UNSUPPORTED (exit 2)
    let cfn_file = ws.join("cfn.yaml");
    assert!(fs::write(
        &cfn_file,
        "AWSTemplateFormatVersion: '2010-09-09'\nResources: {}\n"
    )
    .is_ok());
    let non_tf = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "propose", "--doc", "sync-doc", "--source"])
        .arg(&cfn_file)
        .args(["--kind", "cloudformation"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(non_tf.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&non_tf.stderr).contains("UNSUPPORTED"));

    // 3. `sync propose --doc sync-doc --source infra.tf --direction iac-to-diagram --policy manual_approval_merge`
    let prop_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "propose", "--doc", "sync-doc", "--source"])
        .arg(&tf_file)
        .args([
            "--direction",
            "iac-to-diagram",
            "--policy",
            "manual_approval_merge",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        prop_out.status.success(),
        "sync propose failed: {}",
        String::from_utf8_lossy(&prop_out.stderr)
    );
    let prop_stdout = String::from_utf8_lossy(&prop_out.stdout);
    assert!(!prop_stdout.contains("approval_token"));
    assert!(!prop_stdout.contains("signature"));
    let prop_json: Value = serde_json::from_str(&prop_stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let proposal_id = prop_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(proposal_id.starts_with("prop_drift_"));

    // 4. `sync apply` without `--yes` exits 4, then with `--yes` commits!
    let apply_no_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "apply", &proposal_id])
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(apply_no_yes.status.code(), Some(4));

    let apply_ok = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "apply", &proposal_id, "--yes", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        apply_ok.status.success(),
        "sync apply failed: {}",
        String::from_utf8_lossy(&apply_ok.stderr)
    );

    // 5. `sync propose` human output + `sync apply` non-JSON `Applied` output for `diagram-to-iac`
    let create_d2i = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "sync-doc-d2i",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(create_d2i.status.success());

    let prop_d2i = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "propose", "--doc", "sync-doc-d2i", "--source"])
        .arg(&tf_file)
        .args(["--direction", "diagram-to-iac", "--target", "generated.tf"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        prop_d2i.status.success(),
        "sync propose human output failed: {}",
        String::from_utf8_lossy(&prop_d2i.stderr)
    );
    let human_prop = String::from_utf8_lossy(&prop_d2i.stdout);
    assert!(human_prop.contains("Created drift sync proposal 'prop_drift_"));
    let d2i_id = human_prop
        .split('\'')
        .nth(1)
        .unwrap_or_default()
        .to_string();
    assert!(d2i_id.starts_with("prop_drift_"));

    let apply_d2i_human = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "apply", &d2i_id, "--yes"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        apply_d2i_human.status.success(),
        "sync apply diagram-to-iac non-JSON failed: {}",
        String::from_utf8_lossy(&apply_d2i_human.stderr)
    );
    let apply_stdout = String::from_utf8_lossy(&apply_d2i_human.stdout);
    assert!(apply_stdout.contains("written=["), "stdout={apply_stdout}");

    // 6. `sync apply` on uninitialized workspace creates ZERO `.prompt2aws` dir
    let uninit_ws = temp_ws("sync_apply_uninit");
    let uninit_apply = Command::new(bin)
        .args(["--workspace"])
        .arg(&uninit_ws)
        .args(["sync", "apply", "prop_drift_missing"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(uninit_apply.status.code(), Some(2));
    assert!(!uninit_ws.join(".prompt2aws").exists());
    let _ = fs::remove_dir_all(&uninit_ws);

    // 7. `sync propose` symlink / traversal rejection inside workspace
    let traversal = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "sync",
            "propose",
            "--doc",
            "sync-doc",
            "--source",
            "../outside.tf",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(traversal.status.code(), Some(2));

    let link_path = ws.join("symlink_infra.tf");
    #[cfg(unix)]
    let link_created = std::os::unix::fs::symlink(&tf_file, &link_path).is_ok();
    #[cfg(windows)]
    let link_created = std::os::windows::fs::symlink_file(&tf_file, &link_path).is_ok();
    if link_created {
        let sym_out = Command::new(bin)
            .args(["--workspace"])
            .arg(&ws)
            .args(["sync", "propose", "--doc", "sync-doc", "--source"])
            .arg(&link_path)
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(sym_out.status.code(), Some(2));
    }

    let _ = fs::remove_dir_all(&ws);
}

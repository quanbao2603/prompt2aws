//! End-to-end binary integration tests for Executable Cloud Architecture CLI subcommands:
//! `review`, `guardrails`, `iac validate`, `iac import`, `sync diff`, and `sync propose`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn fixture_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(rel)
}

#[test]
fn cli_eca_review_guardrails_iac_and_sync_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    assert!(
        golden.exists(),
        "missing golden fixture: {}",
        golden.display()
    );

    let tmp_dir = std::env::temp_dir().join(format!("p2a_cli_eca_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let safe_tf = tmp_dir.join("safe.tf");
    fs::write(
        &safe_tf,
        r#"resource "aws_s3_bucket" "data" {
  bucket = "prod-data"
}
"#,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    let hostile_tf = tmp_dir.join("hostile.tf");
    fs::write(
        &hostile_tf,
        r#"resource "aws_instance" "evil" {
  ami = "ami-123"
  provisioner "local-exec" {
    command = "id"
  }
}
"#,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    let cfn_yaml = tmp_dir.join("stack.yaml");
    fs::write(
        &cfn_yaml,
        "AWSTemplateFormatVersion: '2010-09-09'\nResources:\n  DataBucket:\n    Type: AWS::S3::Bucket\n",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    // 1. review --format json
    let rev = Command::new(bin)
        .args(["review"])
        .arg(&golden)
        .args(["--budget", "300", "--format", "json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        rev.status.success(),
        "review failed: {}",
        String::from_utf8_lossy(&rev.stderr)
    );
    let rev_json: Value = serde_json::from_slice(&rev.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(rev_json["review"]["findings"].is_array());
    assert!(rev_json["markdown_report"]
        .as_str()
        .unwrap_or_default()
        .contains("Well-Architected"));

    // 2. guardrails --strict --budget 10 (must exit non-zero because budget exceeded -> blocking)
    let gr_strict = Command::new(bin)
        .args(["guardrails"])
        .arg(&golden)
        .args(["--strict", "--budget", "10", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!gr_strict.status.success());
    let gr_json: Value = serde_json::from_slice(&gr_strict.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(gr_json["guardrail_passed"], false);

    // 3. iac validate (safe -> PASS, hostile -> FAIL non-zero)
    let ok_val = Command::new(bin)
        .args(["iac", "validate"])
        .arg(&safe_tf)
        .arg("--json")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(ok_val.status.success());
    let ok_val_json: Value = serde_json::from_slice(&ok_val.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_val_json["valid"], true);

    let bad_val = Command::new(bin)
        .args(["iac", "validate"])
        .arg(&hostile_tf)
        .arg("--json")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!bad_val.status.success());

    // 4. iac import (CloudFormation preview -> requires_approval = true)
    let imp = Command::new(bin)
        .args(["iac", "import"])
        .arg(&cfn_yaml)
        .args(["--kind", "cloudformation", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(imp.status.success());
    let imp_json: Value = serde_json::from_slice(&imp.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(imp_json["requires_approval"], true);
    assert_eq!(imp_json["mapped_count"], 1);

    // 5. sync diff
    let diff = Command::new(bin)
        .args(["sync", "diff", "--diagram"])
        .arg(&golden)
        .args(["--source"])
        .arg(&safe_tf)
        .args(["--kind", "terraform", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(diff.status.success());
    let diff_json: Value = serde_json::from_slice(&diff.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(diff_json["requires_approval"], true);
    assert!(diff_json["stale_candidates"].is_array());

    // 6. sync propose (both directions)
    for dir in ["iac-to-diagram", "diagram-to-iac"] {
        let prop = Command::new(bin)
            .args(["sync", "propose", "--diagram"])
            .arg(&golden)
            .args(["--source"])
            .arg(&safe_tf)
            .args(["--kind", "terraform", "--direction", dir, "--json"])
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(
            prop.status.success(),
            "sync propose --direction {dir} failed: {}",
            String::from_utf8_lossy(&prop.stderr)
        );
        let prop_json: Value = serde_json::from_slice(&prop.stdout)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(prop_json["requires_approval"], true);
    }

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn cli_core_commands_route_through_app_services_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    assert!(golden.exists());

    // 1. validate --json
    let val = Command::new(bin)
        .args(["validate"])
        .arg(&golden)
        .arg("--json")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        val.status.success(),
        "validate failed: {}",
        String::from_utf8_lossy(&val.stderr)
    );
    let val_json: Value = serde_json::from_slice(&val.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(val_json["ok"], true);

    // 2. layout --json
    let lay = Command::new(bin)
        .args(["layout"])
        .arg(&golden)
        .arg("--json")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        lay.status.success(),
        "layout failed: {}",
        String::from_utf8_lossy(&lay.stderr)
    );

    // 3. render --format svg (pure SVG, zero foreignObject)
    let ren = Command::new(bin)
        .args(["render"])
        .arg(&golden)
        .args(["--format", "svg"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        ren.status.success(),
        "render failed: {}",
        String::from_utf8_lossy(&ren.stderr)
    );
    let svg = String::from_utf8_lossy(&ren.stdout);
    assert!(svg.contains("<svg "));
    assert!(!svg.contains("foreignObject"));

    // 4. terraform --dry-run --json-report
    let tf = Command::new(bin)
        .args(["terraform"])
        .arg(&golden)
        .args(["--dry-run", "--json-report"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        tf.status.success(),
        "terraform failed: {}",
        String::from_utf8_lossy(&tf.stderr)
    );
    let tf_json: Value = serde_json::from_slice(&tf.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_json["requires_approval"], true);

    // 5. price --json
    let price = Command::new(bin)
        .args(["price"])
        .arg(&golden)
        .arg("--json")
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        price.status.success(),
        "price failed: {}",
        String::from_utf8_lossy(&price.stderr)
    );
    let price_json: Value = serde_json::from_slice(&price.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(price_json["total_monthly_usd_est"].is_number());

    // 6. simulate --json
    let sim = Command::new(bin)
        .args(["simulate"])
        .arg(&golden)
        .args(["--seed", "42", "--max-events", "5000", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        sim.status.success(),
        "simulate failed: {}",
        String::from_utf8_lossy(&sim.stderr)
    );
    let sim_json: Value = serde_json::from_slice(&sim.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(sim_json["metrics"]["events_processed"].is_number());

    // 7. discover --target mock --dry-run --json-report
    let disc = Command::new(bin)
        .args(["discover", "--target", "mock", "--dry-run", "--json-report"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        disc.status.success(),
        "discover failed: {}",
        String::from_utf8_lossy(&disc.stderr)
    );
    let disc_json: Value = serde_json::from_slice(&disc.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(disc_json["requires_approval"], true);

    // 8. icons info & icons search
    let info = Command::new(bin)
        .args(["icons", "info"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        info.status.success(),
        "icons info failed: {}",
        String::from_utf8_lossy(&info.stderr)
    );
    let info_json: Value = serde_json::from_slice(&info.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(info_json["content_hash"].is_string());

    let search = Command::new(bin)
        .args(["icons", "search", "lambda", "--limit", "5"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        search.status.success(),
        "icons search failed: {}",
        String::from_utf8_lossy(&search.stderr)
    );
    assert!(String::from_utf8_lossy(&search.stdout).contains("lambda"));

    // 9. auth status --json
    let auth = Command::new(bin)
        .args(["auth", "status", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        auth.status.success(),
        "auth status failed: {}",
        String::from_utf8_lossy(&auth.stderr)
    );
    let auth_json: Value = serde_json::from_slice(&auth.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(auth_json["openai"].is_string());
    assert!(auth_json["openai_compatible"].is_string());
    assert!(auth_json["anthropic_compatible"].is_string());

    // 10. iac import honors --dry-run (writes nothing) and writes atomically without --dry-run,
    //     while rejecting `..` path traversal, and `terraform --out <dir> --yes` stages atomically.
    let tmp_dir = std::env::temp_dir().join(format!("p2a_cli_r13c_io_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let cfn_path = tmp_dir.join("stack.yaml");
    fs::write(
        &cfn_path,
        "AWSTemplateFormatVersion: '2010-09-09'\nResources:\n  DataBucket:\n    Type: AWS::S3::Bucket\n",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    let dry_out = tmp_dir.join("should_not_exist.p2a.yaml");
    let imp_dry = Command::new(bin)
        .args(["iac", "import"])
        .arg(&cfn_path)
        .args(["--kind", "cloudformation", "--dry-run", "--out"])
        .arg(&dry_out)
        .env("P2A_WORKSPACE_DIR", &tmp_dir)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(imp_dry.status.success());
    assert!(
        !dry_out.exists(),
        "iac import --dry-run must NOT write --out file"
    );

    let real_out = tmp_dir.join("imported.p2a.yaml");
    let imp_real = Command::new(bin)
        .args(["iac", "import"])
        .arg(&cfn_path)
        .args(["--kind", "cloudformation", "--out"])
        .arg(&real_out)
        .env("P2A_WORKSPACE_DIR", &tmp_dir)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        imp_real.status.success(),
        "iac import --out failed: {}",
        String::from_utf8_lossy(&imp_real.stderr)
    );
    assert!(real_out.is_file());

    // Reject `..` path traversal on `--out`.
    let traversal = Command::new(bin)
        .args(["render"])
        .arg(&golden)
        .args(["--format", "svg", "--out", "../escape.svg"])
        .env("P2A_WORKSPACE_DIR", &tmp_dir)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        !traversal.status.success(),
        "path traversal '..' in --out must be rejected"
    );

    // Atomic staged Terraform directory write (`--out <dir> --yes`).
    let tf_out = tmp_dir.join("tf_bundle");
    let tf_cmd = Command::new(bin)
        .args(["terraform"])
        .arg(&golden)
        .args(["--yes", "--out"])
        .arg(&tf_out)
        .env("P2A_WORKSPACE_DIR", &tmp_dir)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        tf_cmd.status.success(),
        "terraform --out --yes failed: {}",
        String::from_utf8_lossy(&tf_cmd.stderr)
    );
    assert!(tf_out.join("main.tf").is_file());

    let _ = fs::remove_dir_all(&tmp_dir);
}

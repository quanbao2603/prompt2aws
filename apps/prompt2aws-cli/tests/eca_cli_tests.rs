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
            .args(["--kind", "terraform", "--direction", dir])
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

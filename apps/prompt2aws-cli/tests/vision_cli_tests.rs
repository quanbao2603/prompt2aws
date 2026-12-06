//! Offline integration tests for CLI multimodal Vision support (`--provider`, `--base-url`,
//! `--image`, `--dry-run --json-report`) and hidden `vision-score` subcommand (`Wave B3-1B`).

use std::fs::{self, File};
use std::io::Write as _;
use std::path::PathBuf;
use std::process::Command;

use p2a_ai::benchmark::VisionBenchmarkSuiteReport;
use p2a_schema::{parse_json, to_canonical_yaml};
use serde_json::Value;

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_vision_cli_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    assert!(fs::create_dir_all(&dir).is_ok());
    dir
}

fn minimal_png_bytes() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&[
        0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0,
    ]);
    bytes
}

fn minimal_jpeg_bytes() -> Vec<u8> {
    vec![
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0xFF, 0xD9,
    ]
}

fn minimal_webp_bytes() -> Vec<u8> {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&[12, 0, 0, 0]);
    bytes.extend_from_slice(b"WEBP");
    bytes.extend_from_slice(b"VP8 ");
    bytes
}

#[test]
fn cli_accepts_compatible_providers_base_url_and_help_flags() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");

    let help = Command::new(bin)
        .args(["generate", "--help"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("--base-url"));
    assert!(help_text.contains("--image"));
    assert!(help_text.contains("openai-compatible"));
    assert!(help_text.contains("anthropic-compatible"));

    for provider in [
        "openai-compatible",
        "openai_compatible",
        "anthropic-compatible",
        "anthropic_compatible",
    ] {
        let out = Command::new(bin)
            .args([
                "generate",
                "Minimal serverless API",
                "--provider",
                provider,
                "--base-url",
                "https://api.example.invalid/v1",
                "--dry-run",
            ])
            .env_remove("P2A_OPENAI_COMPATIBLE_API_KEY")
            .env_remove("P2A_ANTHROPIC_COMPATIBLE_API_KEY")
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        // Clap accepted the provider + --base-url; runtime exits with code 2 (missing key / provider error), not clap usage error.
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected runtime failure (exit 2) for provider '{provider}' without key, got {:?}; stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn cli_image_validation_rejects_bad_inputs_before_ai_call_and_accepts_valid_images() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let tmp = temp_test_dir("img_validation");

    let valid_png = tmp.join("diagram.png");
    let valid_jpg = tmp.join("diagram.JPG");
    let valid_webp = tmp.join("diagram.webp");
    let bad_ext = tmp.join("diagram.gif");
    let bad_magic = tmp.join("fake.png");
    let huge_png = tmp.join("huge.png");

    assert!(fs::write(&valid_png, minimal_png_bytes()).is_ok());
    assert!(fs::write(&valid_jpg, minimal_jpeg_bytes()).is_ok());
    assert!(fs::write(&valid_webp, minimal_webp_bytes()).is_ok());
    assert!(fs::write(&bad_ext, minimal_png_bytes()).is_ok());
    assert!(fs::write(&bad_magic, b"not-a-png-header").is_ok());

    {
        let mut f = File::create(&huge_png)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(f.write_all(&minimal_png_bytes()).is_ok());
        // Total > 4 MiB (4 * 1024 * 1024 = 4_194_304)
        let chunk = vec![0u8; 4 * 1024 * 1024];
        assert!(f.write_all(&chunk).is_ok());
    }

    // Valid PNG, JPEG, WebP succeed with mock provider + --dry-run --json-report.
    for img in [&valid_png, &valid_jpg, &valid_webp] {
        let out = Command::new(bin)
            .args([
                "generate",
                "Reconstruct AWS diagram",
                "--provider",
                "mock",
                "--dry-run",
                "--json-report",
                "--image",
            ])
            .arg(img)
            .env("P2A_WORKSPACE_DIR", &tmp)
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(
            out.status.success(),
            "expected valid image '{}' to succeed; stderr={}",
            img.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: Value = serde_json::from_slice(&out.stdout)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(parsed["status"], "ready_for_approval");
        assert_eq!(parsed["dry_run"], true);
        assert_eq!(parsed["committed"], false);
        assert!(parsed["proposed_document"]["pages"].is_array());
        assert!(parsed.get("pass1_document").is_some());
        assert!(parsed["traces"].is_array());
        assert!(parsed["validation"]["issues"].is_array());
        assert!(parsed["cumulative_tokens"].as_u64().unwrap_or(0) > 0);
    }

    // Invalid extension, wrong magic bytes, > 4 MiB, and missing file MUST fail with exit 1 BEFORE AI provider resolution
    // (proven by passing --provider openai-compatible with NO API key — if AI resolution ran, exit code would be 2).
    for (bad_img, expected_substr) in [
        (&bad_ext, "unsupported image extension"),
        (&bad_magic, "magic bytes"),
        (&huge_png, "exceeds 4 MiB limit"),
        (&tmp.join("missing.png"), "cannot access image file"),
    ] {
        let out = Command::new(bin)
            .args([
                "generate",
                "Reconstruct AWS diagram",
                "--provider",
                "openai-compatible",
                "--dry-run",
                "--image",
            ])
            .arg(bad_img)
            .env_remove("P2A_OPENAI_COMPATIBLE_API_KEY")
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            out.status.code(),
            Some(1),
            "expected exit code 1 (pre-AI validation) for '{}', got {:?}; stderr={}",
            bad_img.display(),
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(expected_substr),
            "expected '{expected_substr}' in stderr, got: {stderr}"
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn cli_dry_run_json_report_emits_telemetry_on_validation_failed_and_edit_with_image() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let tmp = temp_test_dir("json_report_branches");

    let valid_png = tmp.join("diagram.png");
    assert!(fs::write(&valid_png, minimal_png_bytes()).is_ok());

    // 1. Generate a valid document first, then run `edit --image ... --dry-run --json-report`.
    let starter = p2a_schema::canonicalize_document(&p2a_schema::ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: p2a_schema::DocumentMeta {
            id: "test-doc".to_string(),
            title: "Test Doc".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![p2a_schema::ArchitecturePage {
            id: "page_main".to_string(),
            name: "Main".to_string(),
            direction: p2a_schema::FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: p2a_schema::Topology::default(),
            layout_overrides: Default::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    });
    let doc_path = tmp.join("editable.p2a.yaml");
    let yaml = to_canonical_yaml(&starter)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fs::write(&doc_path, yaml).is_ok());

    let edit_ok = Command::new(bin)
        .arg("edit")
        .arg(&doc_path)
        .arg("Apply diagram")
        .args(["--provider", "mock", "--image"])
        .arg(&valid_png)
        .args(["--dry-run", "--json-report"])
        .env("P2A_WORKSPACE_DIR", &tmp)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        edit_ok.status.success(),
        "edit --image --dry-run failed: {}",
        String::from_utf8_lossy(&edit_ok.stderr)
    );
    let edit_ok_json: Value = serde_json::from_slice(&edit_ok.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(edit_ok_json["status"], "ready_for_approval");
    assert!(edit_ok_json["proposed_document"].is_object());

    // 2. Trigger `ValidationFailed` (status != ReadyForApproval) by seeding both mock node IDs
    //    (`mock_lambda_api` and `mock_lambda_worker`) so `MockAiAdapter` hits duplicate node ID.
    let failing_doc_json = serde_json::json!({
        "schema_version": p2a_schema::CURRENT_SCHEMA_VERSION,
        "spec_revision": p2a_schema::CURRENT_SPEC_REVISION,
        "document_revision": 0,
        "meta": { "id": "failing-doc", "title": "Failing Doc" },
        "pages": [{
            "id": "page_main",
            "name": "Main",
            "direction": "LR",
            "profiles": ["aws"],
            "topology": {
                "containers": [],
                "nodes": [
                    {
                        "id": "mock_lambda_api",
                        "kind": "service",
                        "label": "AWS Lambda",
                        "catalog_ref": {
                            "catalog_id": "aws-icons",
                            "entry_id": "service:compute:aws-lambda",
                            "kind": "service",
                            "category": "compute",
                            "slug": "aws-lambda"
                        }
                    },
                    {
                        "id": "mock_lambda_worker",
                        "kind": "service",
                        "label": "AWS Lambda",
                        "catalog_ref": {
                            "catalog_id": "aws-icons",
                            "entry_id": "service:compute:aws-lambda",
                            "kind": "service",
                            "category": "compute",
                            "slug": "aws-lambda"
                        }
                    }
                ],
                "edges": []
            },
            "layout_overrides": {}
        }]
    });
    let failing_doc = parse_json(&failing_doc_json.to_string())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let failing_path = tmp.join("failing.p2a.yaml");
    let failing_yaml = to_canonical_yaml(&failing_doc)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fs::write(&failing_path, failing_yaml).is_ok());

    let edit_fail = Command::new(bin)
        .arg("edit")
        .arg(&failing_path)
        .arg("Add worker")
        .args([
            "--provider",
            "mock",
            "--max-heal",
            "1",
            "--dry-run",
            "--json-report",
        ])
        .env("P2A_WORKSPACE_DIR", &tmp)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(edit_fail.status.code(), Some(1));
    let fail_json: Value = serde_json::from_slice(&edit_fail.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fail_json["status"], "validation_failed");
    assert_eq!(fail_json["committed"], false);
    assert!(fail_json["validation_errors"].as_u64().unwrap_or(0) >= 1);
    assert!(fail_json.get("proposed_document").is_some());
    assert!(fail_json.get("pass1_document").is_some());
    assert!(fail_json["traces"].is_array());
    assert!(!fail_json["traces"]
        .as_array()
        .unwrap_or(&Vec::new())
        .is_empty());
    assert!(fail_json["validation"]["issues"].is_array());
    assert!(fail_json["cumulative_tokens"].as_u64().unwrap_or(0) > 0);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn cli_vision_score_aggregates_batch_and_renders_baseline_delta_markdown() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let tmp = temp_test_dir("vision_score");

    let expected_json = serde_json::json!({
        "id": "case-a-1",
        "description": "Serverless API with bidirectional DynamoDB",
        "ground_truth": {
            "case_id": "case-a-1",
            "containers": [],
            "nodes": [
                { "id": "gw", "slug": "amazon-api-gateway", "label": "API Gateway" },
                { "id": "fn", "slug": "aws-lambda", "label": "Lambda", "subtitle": "Handler" },
                { "id": "db", "slug": "amazon-dynamodb", "label": "DynamoDB" }
            ],
            "edges": [
                {
                    "source_id": "gw",
                    "target_id": "fn",
                    "source_label_or_slug": "API Gateway",
                    "target_label_or_slug": "Lambda",
                    "bidirectional": false
                },
                {
                    "source_id": "fn",
                    "target_id": "db",
                    "source_label_or_slug": "Lambda",
                    "target_label_or_slug": "DynamoDB",
                    "bidirectional": true
                }
            ]
        }
    });
    let expected_path = tmp.join("case-a-1.expected.json");
    assert!(fs::write(&expected_path, expected_json.to_string()).is_ok());

    let manifest_json = serde_json::json!({
        "schema_version": 1,
        "suite_id": "vision-cli-test-suite",
        "cases": [
            {
                "case_id": "case-a-1",
                "image_file": "15.png",
                "tier": "A",
                "is_preflight": true,
                "expected_file": "case-a-1.expected.json",
                "title": "Serverless API"
            },
            {
                "case_id": "case-c-1",
                "image_file": "10.png",
                "tier": "C",
                "is_preflight": false,
                "expected_file": null,
                "title": "Diagnostic thumbnail"
            }
        ]
    });
    let manifest_path = tmp.join("manifest.json");
    assert!(fs::write(&manifest_path, manifest_json.to_string()).is_ok());

    // Build a realistic predicted ArchitectureDocument by running `generate --provider mock` or constructing directly.
    let pred_doc_json = serde_json::json!({
        "schema_version": p2a_schema::CURRENT_SCHEMA_VERSION,
        "spec_revision": p2a_schema::CURRENT_SPEC_REVISION,
        "document_revision": 1,
        "meta": { "id": "pred", "title": "Pred" },
        "pages": [{
            "id": "page_main",
            "name": "Main",
            "direction": "LR",
            "profiles": ["aws"],
            "topology": {
                "containers": [],
                "nodes": [
                    { "id": "n1", "kind": "service", "label": "API Gateway", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:app-integration:amazon-api-gateway", "kind": "service", "category": "app-integration", "slug": "amazon-api-gateway" } },
                    { "id": "n2", "kind": "service", "label": "Lambda", "subtitle": "Handler", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "category": "compute", "slug": "aws-lambda" } },
                    { "id": "n3", "kind": "service", "label": "DynamoDB", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:databases:amazon-dynamodb", "kind": "service", "category": "databases", "slug": "amazon-dynamodb" } }
                ],
                "edges": [
                    { "id": "e1", "from": "n1", "to": "n2", "direction": "one_way" },
                    { "id": "e2", "from": "n2", "to": "n3", "direction": "bidirectional" }
                ]
            },
            "layout_overrides": {}
        }]
    });
    let pred_doc = parse_json(&pred_doc_json.to_string())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut pass1_doc = pred_doc.clone();
    pass1_doc.pages[0].topology.edges.pop();

    let batch_json = serde_json::json!([
        {
            "case_id": "case-a-1",
            "status": "ready_for_approval",
            "predicted": pred_doc,
            "pass1_predicted": pass1_doc,
            "elapsed_ms": 1450,
            "total_tokens": 900,
            "rounds_used": 2,
            "validation_errors": 0,
            "validation_warnings": 0
        },
        {
            "case_id": "case-c-1",
            "status": "validation_failed",
            "predicted": null,
            "pass1_predicted": null,
            "elapsed_ms": 800,
            "total_tokens": 400,
            "rounds_used": 3,
            "validation_errors": 2,
            "validation_warnings": 0,
            "error": "ValidationFailed after 3 rounds"
        }
    ]);
    let batch_path = tmp.join("batch.json");
    assert!(fs::write(&batch_path, batch_json.to_string()).is_ok());

    let base_out_json = tmp.join("baseline-results.json");
    let base_out_md = tmp.join("baseline-report.md");
    let run_base = Command::new(bin)
        .args(["vision-score", "--batch"])
        .arg(&batch_path)
        .args(["--manifest"])
        .arg(&manifest_path)
        .args(["--out-json"])
        .arg(&base_out_json)
        .args(["--out-md"])
        .arg(&base_out_md)
        .args([
            "--phase",
            "baseline",
            "--provider",
            "mock",
            "--model",
            "mock-v1",
            "--endpoint",
            "https://api.example.invalid/v1",
        ])
        .env("P2A_WORKSPACE_DIR", &tmp)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        run_base.status.success(),
        "vision-score baseline failed: {}",
        String::from_utf8_lossy(&run_base.stderr)
    );

    let suite_raw = fs::read_to_string(&base_out_json)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let suite: VisionBenchmarkSuiteReport = serde_json::from_str(&suite_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(suite.suite_id, "vision-cli-test-suite");
    assert_eq!(suite.phase, "baseline");
    assert_eq!(suite.cases.len(), 2);
    let tier_a_report = suite.cases[0]
        .report
        .as_ref()
        .unwrap_or_else(|| unreachable!());
    assert!((tier_a_report.overall_f1 - 1.0).abs() < 1e-6);
    assert!(tier_a_report.pass_delta_f1.unwrap_or(0.0) > 0.0);

    let opt_out_json = tmp.join("optimized-results.json");
    let opt_out_md = tmp.join("final-report.md");
    let run_opt = Command::new(bin)
        .args(["vision-score", "--batch"])
        .arg(&batch_path)
        .args(["--manifest"])
        .arg(&manifest_path)
        .args(["--out-json"])
        .arg(&opt_out_json)
        .args(["--out-md"])
        .arg(&opt_out_md)
        .args(["--baseline"])
        .arg(&base_out_json)
        .args(["--phase", "optimized"])
        .env("P2A_WORKSPACE_DIR", &tmp)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        run_opt.status.success(),
        "vision-score optimized failed: {}",
        String::from_utf8_lossy(&run_opt.stderr)
    );
    let md = fs::read_to_string(&opt_out_md)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(md.contains("## Tier Summary"));
    assert!(md.contains("## Before vs After (Tier Deltas)"));
    assert!(md.contains("## Per-Image F1 Breakdown"));
    assert!(md.contains("case-a-1"));
    assert!(md.contains("case-c-1"));

    let _ = fs::remove_dir_all(&tmp);
}

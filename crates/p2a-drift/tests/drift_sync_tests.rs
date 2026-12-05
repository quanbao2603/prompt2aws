//! Tests for `p2a-drift` (ECA-5 & ECA-6 DoD).

use std::collections::BTreeMap;

use p2a_drift::{
    compare_diagram_with_source, normalize_document_to_source_graph, propose_diagram_to_iac_patch,
    propose_source_to_diagram_patch, ArchitectureSourceKind, DriftKind, SourceOfTruthPolicy,
};
use p2a_iac::import_terraform_hcl;
use p2a_schema::layout::NodeLayoutOverride;
use p2a_schema::parse_yaml;
use serde_json::json;

const GOLDEN_SHORTHAND: &str =
    include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");

#[test]
fn presentation_only_layout_pin_produces_zero_iac_diff_while_semantic_edit_proposes_hcl_patch() {
    let base = parse_yaml(GOLDEN_SHORTHAND)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Presentation-only pin edit -> MUST skip IaC diff completely (§6 C7)!
    let mut layout_only = base.clone();
    layout_only.pages[0].layout_overrides.nodes.insert(
        "apigw".to_string(),
        NodeLayoutOverride {
            x: Some(256.0),
            y: Some(128.0),
            pinned: true,
            ..Default::default()
        },
    );
    let no_diff = propose_diagram_to_iac_patch(&base, &layout_only)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(no_diff.presentation_only_skipped);
    assert!(no_diff.operations.is_empty());
    assert!(!no_diff.requires_approval);

    // 2. Semantic property change -> generates structured IaC proposal with requires_approval = true
    let mut semantic_changed = base.clone();
    semantic_changed.pages[0].topology.nodes[0]
        .metadata
        .insert("https_only".to_string(), json!(true));
    let prop = propose_diagram_to_iac_patch(&base, &semantic_changed)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!prop.presentation_only_skipped);
    assert!(!prop.operations.is_empty());
    assert!(prop.requires_approval);
}

#[test]
fn drift_diff_and_source_to_diagram_sync_preserve_stale_candidates_and_layout_pins() {
    let mut tf_v1 = BTreeMap::new();
    tf_v1.insert(
        "main.tf".to_string(),
        r#"
resource "aws_s3_bucket" "logs" {
  bucket = "app-logs"
}
resource "aws_db_instance" "orders" {
  storage_encrypted = false
  multi_az = false
}
"#
        .to_string(),
    );
    let mut diagram = import_terraform_hcl("repo-v1", &tf_v1).document;
    // User pins `tf_aws_s3_bucket_logs` on canvas
    diagram.pages[0].layout_overrides.nodes.insert(
        "tf_aws_s3_bucket_logs".to_string(),
        NodeLayoutOverride {
            x: Some(300.0),
            y: Some(200.0),
            pinned: true,
            ..Default::default()
        },
    );

    // Updated Terraform v2 removes `logs`, hardens `orders`, and adds `worker` Lambda
    let mut tf_v2 = BTreeMap::new();
    tf_v2.insert(
        "main.tf".to_string(),
        r#"
resource "aws_db_instance" "orders" {
  storage_encrypted = true
  multi_az = true
}
resource "aws_lambda_function" "worker" {
  function_name = "orders-worker"
}
"#
        .to_string(),
    );
    let source_doc = import_terraform_hcl("repo-v2", &tf_v2).document;
    let src_graph = normalize_document_to_source_graph(
        &source_doc,
        ArchitectureSourceKind::TerraformSource,
        "repo-v2",
        "2026-12-03T19:00:00Z",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    let drift = compare_diagram_with_source(
        &diagram,
        &src_graph,
        SourceOfTruthPolicy::ManualApprovalMerge,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(drift.requires_approval);
    assert!(drift
        .items
        .iter()
        .any(|i| i.kind == DriftKind::AddedInSource));
    assert!(drift
        .items
        .iter()
        .any(|i| i.kind == DriftKind::RemovedFromSource && i.stale_candidate));
    assert!(drift.items.iter().any(|i| i.kind == DriftKind::Conflict));
    assert_eq!(drift.stale_candidates, vec!["tf_aws_s3_bucket_logs"]);

    // Source -> Diagram proposal MUST NOT delete stale candidates and MUST preserve layout pins!
    let sync_prop = propose_source_to_diagram_patch(&diagram, &source_doc, &drift)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(sync_prop.requires_approval);
    assert!(sync_prop.layout_pins_preserved);
    assert_eq!(
        sync_prop.stale_candidates_preserved,
        vec!["tf_aws_s3_bucket_logs"]
    );
    assert!(
        !sync_prop
            .topology_patch
            .operations
            .iter()
            .any(|op| matches!(op, p2a_schema::patch::TopologyOperation::DeleteNode { .. })),
        "Source->Diagram sync must NEVER auto-delete missing nodes"
    );
}

#[test]
fn drift_error_exposes_stable_codes_and_non_retryable_classification() {
    use p2a_drift::{drift_error_codes, DriftError};

    let cases = [
        (
            DriftError::InvalidInput {
                reason: "empty source".to_string(),
            },
            drift_error_codes::INVALID_INPUT,
        ),
        (
            DriftError::ParseError {
                reason: "bad syntax".to_string(),
            },
            drift_error_codes::PARSE_ERROR,
        ),
        (
            DriftError::LimitExceeded {
                limit: "max_resources",
                actual: 501,
                max: 500,
            },
            drift_error_codes::LIMIT_EXCEEDED,
        ),
        (
            DriftError::SyncConflict {
                reason: "stale fingerprint".to_string(),
            },
            drift_error_codes::SYNC_CONFLICT,
        ),
        (
            DriftError::FingerprintFailed {
                reason: "canonicalize failed".to_string(),
            },
            drift_error_codes::FINGERPRINT_FAILED,
        ),
    ];

    for (err, expected_code) in cases {
        assert_eq!(err.code(), expected_code);
        assert!(!err.is_retryable());
        assert!(err.to_string().contains(expected_code));
    }
}

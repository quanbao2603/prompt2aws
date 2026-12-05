//! Integration tests for `p2a-well-architected::autofix` (Wave U2-A).

use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyOperation};
use p2a_schema::{parse_yaml, ArchitectureDocument, ContainerKind};
use p2a_well_architected::{
    is_autofix_supported, propose_finding_autofix, review_architecture,
    well_architected_error_codes, FindingStatus, PolicyWaiver, ReviewOptions, WellArchitectedError,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn apply_and_verify_cleared(
    doc: &ArchitectureDocument,
    rule_id: &str,
    opts: &ReviewOptions,
) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let report = review_architecture(doc, opts)?;
    let finding = report
        .findings
        .iter()
        .find(|f| f.rule_id == rule_id)
        .ok_or_else(|| format!("expected finding for rule {rule_id}"))?;
    assert!(
        finding.autofix_available,
        "expected autofix_available=true for {rule_id}"
    );

    let plan = propose_finding_autofix(doc, &finding.finding_id, opts)?;
    assert_eq!(plan.finding_id, finding.finding_id);
    assert_eq!(plan.rule_id, rule_id);
    assert!(plan.requires_approval);

    let outcome = apply_topology_patch(doc, &plan.patch)?;
    let patched_doc = match outcome {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected patch conflict: {}", conflict.message).into());
        }
    };

    let after = review_architecture(&patched_doc, opts)?;
    assert!(
        !after
            .findings
            .iter()
            .any(|f| f.finding_id == finding.finding_id),
        "finding {rule_id} ({}) should be cleared after autofix",
        finding.finding_id
    );
    Ok(patched_doc)
}

#[test]
fn all_eight_supported_rules_clear_findings_and_preserve_unrelated_metadata() -> TestResult {
    let yaml = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: "autofix_all_8"
  title: "All 8 AutoFix Rules"
  default_region: "us-east-1"
direction: "LR"
topology:
  containers:
    - id: "aws_cloud"
      kind: "aws_cloud"
      label: "AWS Cloud"
    - id: "vpc_main"
      kind: "vpc"
      label: "Main VPC"
      parent: "aws_cloud"
    - id: "pub_sub"
      kind: "public_subnet"
      label: "Public Subnet"
      parent: "vpc_main"
  nodes:
    - id: "alb_edge"
      label: "Public ALB"
      parent: "pub_sub"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:networking-content-delivery:elastic-load-balancing"
        kind: "service"
        slug: "elastic-load-balancing"
      metadata:
        https_only: false
        owner: "platform"
    - id: "ecs_app"
      label: "App ECS"
      parent: "pub_sub"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:containers:amazon-elastic-container-service"
        kind: "service"
        slug: "amazon-elastic-container-service"
      metadata:
        desired_count: 1
        service_tier: "api"
    - id: "rds_main"
      kind: "database"
      label: "Main RDS"
      parent: "pub_sub"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:databases:amazon-rds"
        kind: "service"
        slug: "amazon-rds"
      metadata:
        multi_az: false
        backup_retention_period: 1
        storage_encrypted: false
        engine: "postgres"
        team: "payments"
    - id: "s3_data"
      label: "Data Bucket"
      parent: "aws_cloud"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:storage:amazon-simple-storage-service"
        kind: "service"
        slug: "amazon-simple-storage-service"
      metadata:
        public_access_block: false
        encrypted: false
        retention_class: "gold"
  edges:
    - id: "e_alb_ecs"
      from: "alb_edge"
      to: "ecs_app"
      relation: "traffic"
    - id: "e_ecs_rds"
      from: "ecs_app"
      to: "rds_main"
      relation: "data_write"
    - id: "e_ecs_s3"
      from: "ecs_app"
      to: "s3_data"
      relation: "data_read"
"#;

    let mut doc = parse_yaml(yaml)?;
    let opts = ReviewOptions::default();

    let supported = [
        "SEC-PUBLIC-DATABASE-001",
        "REL-MULTI-AZ-MISSING-001",
        "REL-BACKUP-MISSING-001",
        "SEC-S3-PUBLIC-001",
        "SEC-ENCRYPTION-MISSING-001",
        "SEC-TLS-MISSING-001",
        "REL-SINGLE-INSTANCE-001",
        "OPS-AUDIT-LOGGING-MISSING-001",
    ];
    for rule_id in supported {
        assert!(is_autofix_supported(rule_id));
        doc = apply_and_verify_cleared(&doc, rule_id, &opts)?;
    }

    // Verify any second encryption finding (e.g. s3_data) can also be fixed.
    while let Some(fid) = review_architecture(&doc, &opts)?
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-ENCRYPTION-MISSING-001")
        .map(|f| f.finding_id.clone())
    {
        let plan = propose_finding_autofix(&doc, &fid, &opts)?;
        if let PatchApplyOutcome::Applied { document, .. } =
            apply_topology_patch(&doc, &plan.patch)?
        {
            doc = *document;
        }
    }

    let final_report = review_architecture(&doc, &opts)?;
    for rule_id in supported {
        assert!(
            !final_report.findings.iter().any(|f| f.rule_id == rule_id),
            "rule {rule_id} should have zero remaining findings"
        );
    }

    // Verify unrelated metadata preserved on every updated node.
    let page = doc.pages.first().ok_or("missing page")?;
    let rds = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "rds_main")
        .ok_or("missing rds_main")?;
    assert_eq!(
        rds.metadata.get("engine"),
        Some(&serde_json::json!("postgres"))
    );
    assert_eq!(
        rds.metadata.get("team"),
        Some(&serde_json::json!("payments"))
    );
    assert_eq!(
        rds.metadata.get("publicly_accessible"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(rds.metadata.get("multi_az"), Some(&serde_json::json!(true)));
    assert_eq!(
        rds.metadata.get("backup_retention_period"),
        Some(&serde_json::json!(7))
    );

    let s3 = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "s3_data")
        .ok_or("missing s3_data")?;
    assert_eq!(
        s3.metadata.get("retention_class"),
        Some(&serde_json::json!("gold"))
    );

    let alb = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "alb_edge")
        .ok_or("missing alb_edge")?;
    assert_eq!(
        alb.metadata.get("owner"),
        Some(&serde_json::json!("platform"))
    );

    let ecs = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "ecs_app")
        .ok_or("missing ecs_app")?;
    assert_eq!(
        ecs.metadata.get("service_tier"),
        Some(&serde_json::json!("api"))
    );

    Ok(())
}

#[test]
fn public_database_vpcless_fallback_creates_valid_vpc_before_private_subnet() -> TestResult {
    let yaml = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: "vpcless_db"
  title: "VPC-less Public DB"
direction: "LR"
topology:
  containers:
    - id: "pub_only"
      kind: "public_subnet"
      label: "Orphan Public Subnet"
  nodes:
    - id: "db_orphan"
      kind: "database"
      label: "Orphan RDS"
      parent: "pub_only"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:databases:amazon-rds"
        kind: "service"
        slug: "amazon-rds"
      metadata:
        custom_note: "keep-me"
"#;
    let doc = parse_yaml(yaml)?;
    let opts = ReviewOptions::default();
    let report = review_architecture(&doc, &opts)?;
    let f = report
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-PUBLIC-DATABASE-001")
        .ok_or("expected SEC-PUBLIC-DATABASE-001")?;

    let plan = propose_finding_autofix(&doc, &f.finding_id, &opts)?;
    let has_add_vpc = plan.patch.operations.iter().any(|op| {
        matches!(
            op,
            TopologyOperation::AddContainer { container }
                if container.kind == ContainerKind::Vpc
        )
    });
    assert!(has_add_vpc, "must create Vpc when none exists");

    for op in &plan.patch.operations {
        if let TopologyOperation::AddContainer { container } = op {
            if container.kind == ContainerKind::PrivateSubnet {
                assert!(
                    container.parent.is_some(),
                    "PrivateSubnet must NEVER be created with parent: None"
                );
            }
        }
    }

    let patched = apply_and_verify_cleared(&doc, "SEC-PUBLIC-DATABASE-001", &opts)?;
    let page = patched.pages.first().ok_or("missing page")?;
    let db = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "db_orphan")
        .ok_or("missing db_orphan")?;
    assert_eq!(
        db.metadata.get("custom_note"),
        Some(&serde_json::json!("keep-me"))
    );
    Ok(())
}

#[test]
fn public_database_reuses_existing_private_subnet_in_same_vpc() -> TestResult {
    let yaml = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: "reuse_priv_sub"
  title: "Reuse Private Subnet"
direction: "LR"
topology:
  containers:
    - id: "vpc_1"
      kind: "vpc"
      label: "VPC 1"
    - id: "pub_1"
      kind: "public_subnet"
      label: "Public"
      parent: "vpc_1"
    - id: "priv_existing"
      kind: "private_subnet"
      label: "Existing Private"
      parent: "vpc_1"
  nodes:
    - id: "db_1"
      kind: "database"
      label: "DB 1"
      parent: "pub_1"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:databases:amazon-rds"
        kind: "service"
        slug: "amazon-rds"
"#;
    let doc = parse_yaml(yaml)?;
    let opts = ReviewOptions::default();
    let report = review_architecture(&doc, &opts)?;
    let f = report
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-PUBLIC-DATABASE-001")
        .ok_or("expected SEC-PUBLIC-DATABASE-001")?;

    let plan = propose_finding_autofix(&doc, &f.finding_id, &opts)?;
    assert!(
        !plan
            .patch
            .operations
            .iter()
            .any(|op| matches!(op, TopologyOperation::AddContainer { .. })),
        "should reuse existing PrivateSubnet instead of adding a new container"
    );
    assert!(plan.patch.operations.iter().any(|op| {
        matches!(
            op,
            TopologyOperation::MoveNodeParent { id, parent }
                if id == "db_1" && parent.as_deref() == Some("priv_existing")
        )
    }));
    apply_and_verify_cleared(&doc, "SEC-PUBLIC-DATABASE-001", &opts)?;
    Ok(())
}

#[test]
fn audit_logging_without_compute_adds_node_without_dangling_edge_and_avoids_id_collision(
) -> TestResult {
    let yaml = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: "s3_only"
  title: "S3 Only"
direction: "LR"
topology:
  containers:
    - id: "cloudwatch_logs_audit"
      kind: "component_group"
      label: "Collision Name"
  nodes:
    - id: "bucket_only"
      label: "Solo Bucket"
      catalog_ref:
        catalog_id: "aws-icons"
        entry_id: "service:storage:amazon-simple-storage-service"
        kind: "service"
        slug: "amazon-simple-storage-service"
"#;
    let doc = parse_yaml(yaml)?;
    let opts = ReviewOptions::default();
    let report = review_architecture(&doc, &opts)?;
    let f = report
        .findings
        .iter()
        .find(|f| f.rule_id == "OPS-AUDIT-LOGGING-MISSING-001")
        .ok_or("expected OPS-AUDIT-LOGGING-MISSING-001")?;

    let plan = propose_finding_autofix(&doc, &f.finding_id, &opts)?;
    assert_eq!(plan.patch.operations.len(), 1);
    match &plan.patch.operations[0] {
        TopologyOperation::AddNode { node } => {
            assert_ne!(node.id, "cloudwatch_logs_audit");
            assert_eq!(node.parent, None);
            assert_eq!(
                node.catalog_ref.as_ref().map(|c| c.entry_id.as_str()),
                Some("service:management-tools:amazon-cloudwatch")
            );
        }
        other => return Err(format!("expected AddNode, got {other:?}").into()),
    }

    apply_and_verify_cleared(&doc, "OPS-AUDIT-LOGGING-MISSING-001", &opts)?;
    Ok(())
}

#[test]
fn unknown_findings_are_autofixable_and_golden_aws_fixes_cleanly() -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let opts = ReviewOptions {
        now_epoch_secs: 1_700_000_000,
        monthly_budget_usd: Some(50.0),
        estimated_monthly_usd: Some(500.0),
        include_not_applicable: true,
        ..Default::default()
    };
    let report = review_architecture(&doc, &opts)?;

    // Unknown S3 finding must have autofix_available = true.
    let s3_unknown = report
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-S3-PUBLIC-001" && f.status == FindingStatus::Unknown)
        .ok_or("expected Unknown SEC-S3-PUBLIC-001 on GOLDEN_AWS")?;
    assert!(s3_unknown.autofix_available);
    let plan = propose_finding_autofix(&doc, &s3_unknown.finding_id, &opts)?;
    assert!(matches!(
        apply_topology_patch(&doc, &plan.patch)?,
        PatchApplyOutcome::Applied { .. }
    ));

    // Unsupported rules & NotApplicable must have autofix_available = false.
    let budget = report
        .findings
        .iter()
        .find(|f| f.rule_id == "COST-BUDGET-EXCEEDED-001")
        .ok_or("expected COST-BUDGET-EXCEEDED-001")?;
    assert!(!budget.autofix_available);
    for na in report
        .findings
        .iter()
        .filter(|f| f.status == FindingStatus::NotApplicable)
    {
        assert!(!na.autofix_available);
    }

    apply_and_verify_cleared(&doc, "SEC-S3-PUBLIC-001", &ReviewOptions::default())?;
    apply_and_verify_cleared(
        &doc,
        "SEC-ENCRYPTION-MISSING-001",
        &ReviewOptions::default(),
    )?;
    Ok(())
}

#[test]
fn invalid_finding_id_unsupported_rule_and_waived_finding_return_typed_errors() -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let opts = ReviewOptions {
        now_epoch_secs: 1_700_000_000,
        monthly_budget_usd: Some(50.0),
        estimated_monthly_usd: Some(500.0),
        ..Default::default()
    };
    let report = review_architecture(&doc, &opts)?;

    let err_empty = propose_finding_autofix(&doc, "   ", &opts)
        .err()
        .ok_or("expected error for empty finding_id")?;
    assert_eq!(
        err_empty.code(),
        well_architected_error_codes::INVALID_INPUT
    );

    let err_missing = propose_finding_autofix(&doc, "fnd_nonexistent_1234", &opts)
        .err()
        .ok_or("expected error for unknown finding_id")?;
    assert!(matches!(
        err_missing,
        WellArchitectedError::InvalidInput { .. }
    ));

    let budget = report
        .findings
        .iter()
        .find(|f| f.rule_id == "COST-BUDGET-EXCEEDED-001")
        .ok_or("expected COST-BUDGET-EXCEEDED-001")?;
    let err_unsupported = propose_finding_autofix(&doc, &budget.finding_id, &opts)
        .err()
        .ok_or("expected error for unsupported rule")?;
    assert_eq!(
        err_unsupported.code(),
        well_architected_error_codes::INVALID_INPUT
    );

    let s3_finding = report
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-S3-PUBLIC-001")
        .ok_or("expected SEC-S3-PUBLIC-001 on GOLDEN_AWS")?;
    assert!(s3_finding.autofix_available);
    let waived_opts = ReviewOptions {
        now_epoch_secs: 1_700_000_000,
        waivers: vec![PolicyWaiver {
            waiver_id: "wvr-s3".to_string(),
            finding_id: s3_finding.finding_id.clone(),
            reason: "Covered by account SCP".to_string(),
            owner: "secops".to_string(),
            created_at_epoch_secs: 1_699_999_000,
            expires_at_epoch_secs: 1_700_999_000,
            approved_by: "lead".to_string(),
            source_revision: doc.document_revision,
        }],
        ..Default::default()
    };
    let waived_rep = review_architecture(&doc, &waived_opts)?;
    let waived_s3 = waived_rep
        .findings
        .iter()
        .find(|f| f.finding_id == s3_finding.finding_id)
        .ok_or("expected waived s3 finding")?;
    assert_eq!(waived_s3.status, FindingStatus::Waived);
    assert!(!waived_s3.autofix_available);
    let err_waived = propose_finding_autofix(&doc, &s3_finding.finding_id, &waived_opts)
        .err()
        .ok_or("expected error for waived finding")?;
    assert_eq!(
        err_waived.code(),
        well_architected_error_codes::INVALID_INPUT
    );

    Ok(())
}

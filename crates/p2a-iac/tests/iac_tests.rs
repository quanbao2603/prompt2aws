//! Tests for `p2a-iac`: deterministic HCL generation, secret hygiene, and validation blocking.

use p2a_catalog::CatalogRegistry;
use p2a_iac::{generate_terraform_bundle, IacError};
use p2a_schema::{fingerprint_full, parse_yaml};
use p2a_validator::ValidatorOptions;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn golden_aws_generates_deterministic_terraform_bundle_without_mutating_doc() {
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let before_fp = fingerprint_full(&doc).ok().unwrap_or_default();
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let b1 = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let b2 = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert_eq!(b1, b2, "Terraform HCL output must be byte-deterministic");
    assert!(b1.requires_approval);
    assert!(b1.files.contains_key("providers.tf"));
    assert!(b1.files.contains_key("variables.tf"));
    assert!(b1.files.contains_key("main.tf"));
    assert!(b1.files.contains_key("outputs.tf"));
    assert!(b1
        .mapped_resources
        .iter()
        .any(|r| r.starts_with("aws_vpc.")));
    assert!(b1
        .mapped_resources
        .iter()
        .any(|r| r.starts_with("aws_s3_bucket.")));
    assert_eq!(fingerprint_full(&doc).ok().unwrap_or_default(), before_fp);
}

#[test]
fn terraform_generator_blocks_plaintext_secrets_in_variables() {
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.profiles.iac = Some(p2a_schema::profiles::IacProfileConfig {
        target: Some("terraform".to_string()),
        provider_version: None,
        variables: [(
            "db_password".to_string(),
            serde_json::Value::String("super-secret-pass-123".to_string()),
        )]
        .into_iter()
        .collect(),
    });
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let err = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default());
    assert!(matches!(err, Err(IacError::SecretDetected { .. })));
}

#[test]
fn terraform_generator_rejects_dependency_cycles_and_escapes_hcl_interpolation() {
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. HCL interpolation injection inside a mapped AWS node label MUST be escaped (`$$` and `\"`).
    if let Some(target) = doc.pages[0].topology.nodes.iter_mut().find(|n| {
        n.id == "s3_cur"
            || n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug.contains("simple-storage"))
    }) {
        target.label = r#"Inject "${file("/etc/passwd")}" safely"#.to_string();
    }
    let bundle = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let main_tf = bundle
        .files
        .get("main.tf")
        .map(String::as_str)
        .unwrap_or("");
    assert!(main_tf.contains(r#"\"$${file(\"/etc/passwd\")}\""#));
    assert!(!main_tf.contains(r#""${file("#));
    assert!(!bundle
        .files
        .get("providers.tf")
        .map(String::as_str)
        .unwrap_or("")
        .contains("access_key"));

    // 2. Circular `iac_dependency` edges MUST return `IacError::DependencyCycle`.
    let n0 = doc.pages[0].topology.nodes[0].id.clone();
    let n1 = doc.pages[0].topology.nodes[1].id.clone();
    doc.pages[0].topology.edges.push(p2a_schema::Edge {
        id: "e_cycle_1".to_string(),
        from: n0.clone(),
        to: n1.clone(),
        label: None,
        description: None,
        direction: p2a_schema::EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: Some(true),
        simulation_action: None,
    });
    doc.pages[0].topology.edges.push(p2a_schema::Edge {
        id: "e_cycle_2".to_string(),
        from: n1,
        to: n0,
        label: None,
        description: None,
        direction: p2a_schema::EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: Some(true),
        simulation_action: None,
    });
    let cycle_err = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default());
    assert!(matches!(cycle_err, Err(IacError::DependencyCycle { .. })));
}

#[test]
fn sprint2_templates_cover_all_common_aws_services_with_valid_hcl_and_no_plaintext_passwords() {
    let yaml = r#"
schema_version: 1
spec_revision: "1.1"
meta:
  id: sprint2_full_aws_stack
  title: Full Production AWS Stack
  default_region: us-east-1
pages:
  - id: page_main
    name: Main
    direction: LR
    profiles: [aws]
    topology:
      containers:
        - id: vpc_main
          kind: vpc
          label: Production VPC
        - id: pub_sub
          kind: public_subnet
          label: Public Subnet A
          parent: vpc_main
        - id: priv_sub
          kind: private_subnet
          label: Private Subnet A
          parent: vpc_main
      nodes:
        - id: cf
          kind: service
          label: Edge CloudFront
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-cloudfront", kind: service, slug: "amazon-cloudfront" }
        - id: api
          kind: service
          label: Public API Gateway
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-api-gateway", kind: service, slug: "amazon-api-gateway" }
        - id: role_app
          kind: service
          label: App IAM Role
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:aws-identity-and-access-management", kind: service, slug: "aws-identity-and-access-management" }
        - id: igw
          kind: service
          label: Internet Gateway
          parent: vpc_main
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:networking-content-delivery:amazon-vpc-internet-gateway", kind: resource, slug: "amazon-vpc-internet-gateway" }
        - id: nat
          kind: service
          label: NAT Gateway
          parent: pub_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:networking-content-delivery:amazon-vpc-nat-gateway", kind: resource, slug: "amazon-vpc-nat-gateway" }
        - id: alb
          kind: service
          label: Public ALB
          parent: pub_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:networking-content-delivery:elastic-load-balancing-application-load-balancer", kind: resource, slug: "elastic-load-balancing-application-load-balancer" }
        - id: rds
          kind: service
          label: Primary Postgres RDS
          parent: priv_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: service, slug: "amazon-rds" }
        - id: redis
          kind: service
          label: Session ElastiCache Redis
          parent: priv_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-elasticache", kind: service, slug: "amazon-elasticache" }
        - id: s3_logs
          kind: service
          label: Audit S3 Bucket
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: service, slug: "amazon-simple-storage-service" }
        - id: fn_worker
          kind: service
          label: Async Lambda Worker
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: service, slug: "aws-lambda" }
      edges:
        - id: e1
          from: cf
          to: alb
          direction: one_way
        - id: e2
          from: alb
          to: rds
          direction: one_way
        - id: e3
          from: alb
          to: redis
          direction: one_way
"#;

    let doc = parse_yaml(yaml).ok().unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bundle = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert!(bundle.requires_approval);
    // 10/10 common AWS services mapped (100% >= 90% DoD target)
    assert!(
        bundle.unmapped_ids.is_empty(),
        "expected 100% mapping of common AWS services, unmapped: {:?}",
        bundle.unmapped_ids
    );

    let main_tf = bundle
        .files
        .get("main.tf")
        .map(String::as_str)
        .unwrap_or_default();
    for required_block in [
        "resource \"aws_lb\" \"alb\"",
        "resource \"aws_lb_target_group\" \"alb_tg\"",
        "resource \"aws_cloudfront_distribution\" \"cf\"",
        "resource \"aws_apigatewayv2_api\" \"api\"",
        "resource \"aws_db_instance\" \"rds\"",
        "resource \"aws_db_subnet_group\" \"rds_subnets\"",
        "resource \"aws_elasticache_replication_group\" \"redis\"",
        "resource \"aws_internet_gateway\" \"igw\"",
        "resource \"aws_nat_gateway\" \"nat\"",
        "resource \"aws_iam_role\" \"role_app\"",
    ] {
        assert!(
            main_tf.contains(required_block),
            "expected main.tf to contain `{required_block}`"
        );
    }
    assert!(main_tf.contains("manage_master_user_password = true"));
    assert!(!main_tf.contains("password = \""));

    // Generated bundle (including `aws_db_instance` with `manage_master_user_password = true`)
    // MUST pass offline HCL validation without a false-positive `IAC_SECRET_DETECTED`.
    let report = p2a_iac::validate_hcl_files(&bundle.files);
    assert!(
        report.valid,
        "generated Sprint 2 bundle (including manage_master_user_password = true) failed HCL validation: {:?}",
        report.diagnostics
    );
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == "IAC_SECRET_DETECTED"),
        "manage_master_user_password = true must not trigger IAC_SECRET_DETECTED"
    );
}

#[test]
fn hcl_validator_allows_safe_rds_manage_master_user_password_boolean_and_blocks_real_passwords() {
    let mut safe_files = std::collections::BTreeMap::new();
    safe_files.insert(
        "rds.tf".to_string(),
        r#"
resource "aws_db_instance" "orders" {
  identifier                  = "orders-db"
  engine                      = "postgres"
  instance_class              = "db.t4g.medium"
  allocated_storage           = 20
  manage_master_user_password = true
  storage_encrypted           = true
  username                    = "dbadmin"
}
"#
        .to_string(),
    );
    let safe_report = p2a_iac::validate_hcl_files(&safe_files);
    assert!(
        safe_report.valid,
        "safe aws_db_instance with manage_master_user_password = true must pass: {:?}",
        safe_report.diagnostics
    );

    // Real plaintext password (or string value on password-like attr) MUST still be blocked!
    let mut unsafe_files = std::collections::BTreeMap::new();
    unsafe_files.insert(
        "rds_bad.tf".to_string(),
        r#"
resource "aws_db_instance" "orders" {
  identifier                  = "orders-db"
  manage_master_user_password = true
  password                    = "SuperSecretDbPassword123!"
}
"#
        .to_string(),
    );
    let unsafe_report = p2a_iac::validate_hcl_files(&unsafe_files);
    assert!(!unsafe_report.valid);
    assert!(unsafe_report
        .diagnostics
        .iter()
        .any(|d| d.code == "IAC_SECRET_DETECTED"));
}

#[test]
fn iac_error_exposes_stable_codes_and_typed_import_errors() {
    use p2a_iac::{
        iac_error_codes, import_cloudformation_template, import_terraform_json, MAX_HCL_BYTES,
    };

    // Invalid Terraform JSON -> IacError::ParseError
    let tf_parse_err = import_terraform_json("bad", "{not-json");
    assert!(matches!(tf_parse_err, Err(IacError::ParseError { .. })));
    if let Err(err) = tf_parse_err {
        assert_eq!(err.code(), iac_error_codes::PARSE_ERROR);
        assert!(!err.is_retryable());
    }

    // Missing Resources in CloudFormation -> IacError::InvalidInput
    let cfn_missing_err =
        import_cloudformation_template("missing", "AWSTemplateFormatVersion: '2010-09-09'");
    assert!(matches!(
        cfn_missing_err,
        Err(IacError::InvalidInput { .. })
    ));
    if let Err(err) = cfn_missing_err {
        assert_eq!(err.code(), iac_error_codes::INVALID_INPUT);
        assert!(!err.is_retryable());
    }

    // Oversized CloudFormation template -> IacError::LimitExceeded
    let huge = "a".repeat(MAX_HCL_BYTES + 1);
    let cfn_limit_err = import_cloudformation_template("huge", &huge);
    assert!(matches!(cfn_limit_err, Err(IacError::LimitExceeded { .. })));
    if let Err(err) = cfn_limit_err {
        assert_eq!(err.code(), iac_error_codes::LIMIT_EXCEEDED);
        assert!(!err.is_retryable());
    }

    // All remaining variants expose matching stable codes & non-retryable.
    assert_eq!(
        IacError::SecretDetected {
            location: "var".to_string()
        }
        .code(),
        iac_error_codes::SECRET_HYGIENE_BLOCKED
    );
    assert_eq!(
        IacError::DependencyCycle {
            cycle_nodes: "a -> b".to_string()
        }
        .code(),
        iac_error_codes::DEPENDENCY_CYCLE
    );
    assert_eq!(
        IacError::PageNotFound {
            page_id: "p1".to_string()
        }
        .code(),
        iac_error_codes::PAGE_NOT_FOUND
    );
    assert_eq!(
        IacError::Internal {
            message: "err".to_string()
        }
        .code(),
        iac_error_codes::INTERNAL
    );
}

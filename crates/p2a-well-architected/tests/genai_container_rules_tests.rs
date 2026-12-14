//! Wave U10-1 tests for GenAI (Bedrock), Edge (API Gateway, CloudFront OAC/WAF),
//! and Container (ECS/EKS Multi-AZ) Well-Architected rules and evidence-gated Auto-Fix.

use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyOperation};
use p2a_schema::{parse_yaml, validate_document, ArchitectureDocument};
use p2a_well_architected::{
    builtin_rule_catalog, evaluate_guardrails, is_autofix_supported, propose_finding_autofix,
    review_architecture, ruleset_hash, well_architected_error_codes, FindingSeverity,
    FindingStatus, ReviewOptions, RULESET_VERSION,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn opts_na() -> ReviewOptions {
    ReviewOptions {
        include_not_applicable: true,
        ..Default::default()
    }
}

fn find_rule_finding<'a>(
    rep: &'a p2a_well_architected::ArchitectureReviewReport,
    rule_id: &str,
    node_id: Option<&str>,
) -> Option<&'a p2a_well_architected::ArchitectureFinding> {
    rep.findings.iter().find(|f| {
        f.rule_id == rule_id && node_id.is_none_or(|id| f.affected_ids.iter().any(|a| a == id))
    })
}

fn roundtrip_autofix(
    doc: &ArchitectureDocument,
    rule_id: &str,
    target_node_id: &str,
) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let opts = ReviewOptions::default();
    let before = review_architecture(doc, &opts)?;
    let finding = find_rule_finding(&before, rule_id, Some(target_node_id))
        .ok_or_else(|| format!("expected finding {rule_id} on {target_node_id}"))?;
    assert_eq!(finding.status, FindingStatus::Open);
    assert!(
        finding.autofix_available,
        "expected autofix_available=true for {rule_id}"
    );

    let plan = propose_finding_autofix(doc, &finding.finding_id, &opts)?;
    assert!(plan.requires_approval);
    assert!(
        !plan
            .patch
            .operations
            .iter()
            .any(|op| matches!(op, TopologyOperation::AddNode { .. })),
        "evidence-gated U10 autofix for {rule_id} must never fabricate nodes"
    );

    let mut stale = plan.patch.clone();
    stale.base_topology_fingerprint = "sha256:stale".to_string();
    assert!(matches!(
        apply_topology_patch(doc, &stale)?,
        PatchApplyOutcome::Conflict { .. }
    ));

    let applied = match apply_topology_patch(doc, &plan.patch)? {
        PatchApplyOutcome::Applied {
            document,
            validation,
            ..
        } => {
            assert!(!validation.has_errors());
            *document
        }
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    assert!(!validate_document(&applied).has_errors());

    let after = review_architecture(&applied, &opts)?;
    assert!(
        find_rule_finding(&after, rule_id, Some(target_node_id)).is_none(),
        "expected {rule_id} on {target_node_id} to resolve to Pass after autofix"
    );
    Ok(applied)
}

#[test]
fn ruleset_version_catalog_38_and_hash_determinism() -> TestResult {
    assert_eq!(RULESET_VERSION, "aws-wa-guardrails/1.2");
    let catalog = builtin_rule_catalog();
    assert_eq!(catalog.len(), 38);
    let h1 = ruleset_hash();
    let h2 = ruleset_hash();
    assert_eq!(h1, h2);
    assert!(h1.starts_with("sha256:"));

    // Every non-applicable rule appears cleanly on an S3-only doc when include_not_applicable=true.
    let s3_only = parse_yaml(
        r#"
schema_version: 1
meta: { id: "s3_only_na", title: "S3 Only" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "s3_1"
          label: "Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
"#,
    )?;
    let rep_na = review_architecture(&s3_only, &opts_na())?;
    for rule_id in [
        "SEC-BEDROCK-GUARDRAILS-001",
        "OPS-BEDROCK-LOGGING-001",
        "COST-BEDROCK-TOKEN-BUDGET-001",
        "SEC-APIGW-AUTH-001",
        "REL-APIGW-THROTTLING-001",
        "SEC-CLOUDFRONT-OAC-001",
        "SEC-CLOUDFRONT-WAF-001",
        "REL-ECS-MULTIAZ-001",
        "REL-EKS-MULTIAZ-001",
    ] {
        let f = find_rule_finding(&rep_na, rule_id, None)
            .ok_or_else(|| format!("expected NotApplicable entry for {rule_id}"))?;
        assert_eq!(f.status, FindingStatus::NotApplicable);
    }
    Ok(())
}

#[test]
fn bedrock_guardrails_logging_and_token_budget_cover_all_states_and_traps() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "bedrock_states", title: "Bedrock States" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "br_pass"
          label: "Bedrock Pass"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
          metadata:
            guardrail_id: "gr-prod-99"
            guardrails_enabled: true
            invocation_logging_enabled: true
            logging_destination: "/aws/bedrock/invocations"
            max_tokens_budget: 250000
        - id: "br_unknown"
          label: "Bedrock Unknown"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
        - id: "br_bool_trap"
          label: "Bedrock Bool Trap"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
          metadata:
            guardrails_enabled: true
            invocation_logging_enabled: true
            max_tokens_budget: 0
        - id: "br_placeholder_trap"
          label: "Bedrock Placeholder"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
          metadata:
            guardrail_id: "guardrail_placeholder"
            guardrail_placeholder: "temp"
            invocation_logging_enabled: false
            provisioned_throughput_budget_checked: false
"#,
    )?;
    let rep = review_architecture(&doc, &ReviewOptions::default())?;

    // Pass node emits 0 Open/Unknown for the 3 Bedrock rules.
    for r in [
        "SEC-BEDROCK-GUARDRAILS-001",
        "OPS-BEDROCK-LOGGING-001",
        "COST-BEDROCK-TOKEN-BUDGET-001",
    ] {
        assert!(find_rule_finding(&rep, r, Some("br_pass")).is_none());

        let unk = find_rule_finding(&rep, r, Some("br_unknown"))
            .ok_or_else(|| format!("expected Unknown {r} on br_unknown"))?;
        assert_eq!(unk.status, FindingStatus::Unknown);
        assert!(!unk.autofix_available);
    }

    // Boolean-only flags and placeholders must be Open and NOT autofixable without evidence.
    for node_id in ["br_bool_trap", "br_placeholder_trap"] {
        for r in [
            "SEC-BEDROCK-GUARDRAILS-001",
            "OPS-BEDROCK-LOGGING-001",
            "COST-BEDROCK-TOKEN-BUDGET-001",
        ] {
            let f = find_rule_finding(&rep, r, Some(node_id))
                .ok_or_else(|| format!("expected Open {r} on {node_id}"))?;
            assert_eq!(f.status, FindingStatus::Open);
            assert!(!f.autofix_available);
            let err = propose_finding_autofix(&doc, &f.finding_id, &ReviewOptions::default())
                .err()
                .ok_or("must refuse autofix without real graph/policy evidence")?;
            assert_eq!(err.code(), well_architected_error_codes::INVALID_INPUT);
        }
    }

    // Provisioned Throughput checked also passes COST-BEDROCK-TOKEN-BUDGET-001.
    let pt_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "br_pt", title: "Bedrock PT" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "br_pt"
          label: "Bedrock PT"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
          metadata: { provisioned_throughput_budget_checked: true }
"#,
    )?;
    let pt_rep = review_architecture(&pt_doc, &ReviewOptions::default())?;
    assert!(find_rule_finding(&pt_rep, "COST-BEDROCK-TOKEN-BUDGET-001", Some("br_pt")).is_none());

    Ok(())
}

#[test]
fn bedrock_guardrails_and_logging_autofix_connect_existing_evidence_and_preserve_metadata(
) -> TestResult {
    assert!(is_autofix_supported("SEC-BEDROCK-GUARDRAILS-001"));
    assert!(is_autofix_supported("OPS-BEDROCK-LOGGING-001"));
    assert!(!is_autofix_supported("COST-BEDROCK-TOKEN-BUDGET-001"));

    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "br_fix", title: "Bedrock Fix" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "br_app"
          label: "Bedrock Inference"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
          metadata:
            guardrails_enabled: false
            invocation_logging_enabled: false
            team: "genai-core"
        - id: "gr_existing"
          label: "Org Guardrail"
          iac: { resource_type: "aws_bedrock_guardrail", resource_name: "org_gr" }
          metadata: { guardrail_id: "gr-verified-42" }
        - id: "cw_bedrock_logs"
          label: "Amazon CloudWatch Logs"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cw", kind: "service", slug: "amazon-cloudwatch" }
          iac: { resource_type: "aws_cloudwatch_log_group", resource_name: "bedrock_logs" }
          metadata: { log_group_name: "/aws/bedrock/invocations", retention_in_days: 90 }
"#,
    )?;
    let before_nodes = doc.pages[0].topology.nodes.len();
    let patched1 = roundtrip_autofix(&doc, "SEC-BEDROCK-GUARDRAILS-001", "br_app")?;
    let patched2 = roundtrip_autofix(&patched1, "OPS-BEDROCK-LOGGING-001", "br_app")?;
    assert_eq!(patched2.pages[0].topology.nodes.len(), before_nodes);

    let br = patched2.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "br_app")
        .ok_or("missing br_app")?;
    assert_eq!(
        br.metadata.get("team"),
        Some(&serde_json::json!("genai-core"))
    );
    assert_eq!(
        br.metadata.get("guardrail_id"),
        Some(&serde_json::json!("gr-verified-42"))
    );
    assert_eq!(
        br.metadata.get("logging_destination"),
        Some(&serde_json::json!("/aws/bedrock/invocations"))
    );
    assert!(patched2.pages[0]
        .topology
        .edges
        .iter()
        .any(|e| e.from == "br_app" && e.to == "gr_existing"));
    assert!(patched2.pages[0]
        .topology
        .edges
        .iter()
        .any(|e| e.from == "br_app" && e.to == "cw_bedrock_logs"));
    Ok(())
}

#[test]
fn apigw_auth_and_throttling_cover_all_states_and_policy_autofix() -> TestResult {
    assert!(!is_autofix_supported("SEC-APIGW-AUTH-001"));
    assert!(is_autofix_supported("REL-APIGW-THROTTLING-001"));

    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "apigw_states", title: "APIGW States" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "api_pass_jwt"
          label: "JWT API"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "api", kind: "service", slug: "amazon-api-gateway" }
          metadata:
            authorizer_type: "JWT"
            throttling_rate_limit: 500
            throttling_burst_limit: 1000
        - id: "api_pass_edge"
          label: "Cognito Edge API"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "api", kind: "service", slug: "amazon-api-gateway" }
          metadata:
            throttling_rate_limit: 250
            throttling_burst_limit: 500
        - id: "cognito_1"
          label: "User Pool"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cog", kind: "service", slug: "amazon-cognito" }
        - id: "api_open"
          label: "Open API"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "api", kind: "service", slug: "amazon-api-gateway" }
          metadata:
            authorizer_type: "NONE"
            throttling_enabled: true
            owner: "checkout"
        - id: "api_unknown"
          label: "Unknown API"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "api", kind: "service", slug: "amazon-api-gateway" }
      edges:
        - { id: "e_auth", from: "api_pass_edge", to: "cognito_1", relation: "auth" }
"#,
    )?;
    let rep = evaluate_guardrails(&doc, ReviewOptions::default())?;
    assert!(!rep.guardrail_passed);

    assert!(find_rule_finding(&rep, "SEC-APIGW-AUTH-001", Some("api_pass_jwt")).is_none());
    assert!(find_rule_finding(&rep, "REL-APIGW-THROTTLING-001", Some("api_pass_jwt")).is_none());
    assert!(find_rule_finding(&rep, "SEC-APIGW-AUTH-001", Some("api_pass_edge")).is_none());

    let f_auth_open = find_rule_finding(&rep, "SEC-APIGW-AUTH-001", Some("api_open"))
        .ok_or("expected Critical Open SEC-APIGW-AUTH-001")?;
    assert_eq!(f_auth_open.status, FindingStatus::Open);
    assert_eq!(f_auth_open.severity, FindingSeverity::Critical);
    assert!(!f_auth_open.autofix_available);

    // throttling_enabled: true alone is Open, and without policy limits autofix_available=false (no 1000/2000 default!).
    let f_thr_open = find_rule_finding(&rep, "REL-APIGW-THROTTLING-001", Some("api_open"))
        .ok_or("expected Open REL-APIGW-THROTTLING-001")?;
    assert_eq!(f_thr_open.status, FindingStatus::Open);
    assert!(!f_thr_open.autofix_available);
    assert!(
        propose_finding_autofix(&doc, &f_thr_open.finding_id, &ReviewOptions::default()).is_err()
    );

    let f_auth_unk = find_rule_finding(&rep, "SEC-APIGW-AUTH-001", Some("api_unknown"))
        .ok_or("expected Unknown SEC-APIGW-AUTH-001")?;
    assert_eq!(f_auth_unk.status, FindingStatus::Unknown);
    let f_thr_unk = find_rule_finding(&rep, "REL-APIGW-THROTTLING-001", Some("api_unknown"))
        .ok_or("expected Unknown REL-APIGW-THROTTLING-001")?;
    assert_eq!(f_thr_unk.status, FindingStatus::Unknown);

    // With explicit policy rate/burst on x-p2a-policy -> autofix applies policy limits (NOT 1000/2000).
    let policy_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "apigw_policy", title: "APIGW Policy" }
extensions:
  x-p2a-policy:
    apigw_throttling_rate_limit: 120
    apigw_throttling_burst_limit: 240
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "api_fix"
          label: "Policy API"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "api", kind: "service", slug: "amazon-api-gateway" }
          metadata:
            authorizer_type: "IAM"
            throttling_enabled: false
            service_tier: "payments"
"#,
    )?;
    let patched = roundtrip_autofix(&policy_doc, "REL-APIGW-THROTTLING-001", "api_fix")?;
    let api_node = &patched.pages[0].topology.nodes[0];
    assert_eq!(
        api_node.metadata.get("throttling_rate_limit"),
        Some(&serde_json::json!(120))
    );
    assert_eq!(
        api_node.metadata.get("throttling_burst_limit"),
        Some(&serde_json::json!(240))
    );
    assert_eq!(
        api_node.metadata.get("service_tier"),
        Some(&serde_json::json!("payments"))
    );
    Ok(())
}

#[test]
fn cloudfront_oac_and_waf_rules_and_evidence_gated_autofix() -> TestResult {
    assert!(is_autofix_supported("SEC-CLOUDFRONT-OAC-001"));
    assert!(is_autofix_supported("SEC-CLOUDFRONT-WAF-001"));

    // 1. NotApplicable for OAC when CloudFront has no S3 edge; Unknown for WAF when bare.
    let no_s3 = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cf_no_s3", title: "CF no S3" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cf_alb"
          label: "CF to ALB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
        - id: "alb_1"
          label: "ALB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "alb", kind: "service", slug: "elastic-load-balancing" }
      edges:
        - { id: "e1", from: "cf_alb", to: "alb_1", relation: "traffic" }
"#,
    )?;
    let rep_no_s3 = review_architecture(&no_s3, &opts_na())?;
    let oac_na = find_rule_finding(&rep_no_s3, "SEC-CLOUDFRONT-OAC-001", None)
        .ok_or("expected OAC NotApplicable")?;
    assert_eq!(oac_na.status, FindingStatus::NotApplicable);
    let waf_unk = find_rule_finding(&rep_no_s3, "SEC-CLOUDFRONT-WAF-001", Some("cf_alb"))
        .ok_or("expected WAF Unknown")?;
    assert_eq!(waf_unk.status, FindingStatus::Unknown);
    assert!(!waf_unk.autofix_available);

    // 2. Boolean-only oac_enabled / waf_enabled without OAC or connected WAF node -> Open, autofix_available=false.
    let no_evidence = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cf_no_ev", title: "CF Bool Only" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cf_1"
          label: "CF"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
          metadata: { oac_enabled: true, waf_enabled: true }
        - id: "s3_1"
          label: "Assets"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { public_access_block: true }
        - id: "waf_unconnected"
          label: "Unconnected WAF"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "waf", kind: "service", slug: "aws-waf" }
      edges:
        - { id: "e1", from: "cf_1", to: "s3_1", relation: "traffic" }
"#,
    )?;
    let rep_ne = review_architecture(&no_evidence, &ReviewOptions::default())?;
    let f_oac_ne = find_rule_finding(&rep_ne, "SEC-CLOUDFRONT-OAC-001", Some("cf_1"))
        .ok_or("expected Open OAC")?;
    assert_eq!(f_oac_ne.status, FindingStatus::Open);
    assert!(!f_oac_ne.autofix_available);

    let f_waf_ne = find_rule_finding(&rep_ne, "SEC-CLOUDFRONT-WAF-001", Some("cf_1"))
        .ok_or("expected Open WAF")?;
    assert_eq!(f_waf_ne.status, FindingStatus::Open);
    assert!(
        !f_waf_ne.autofix_available,
        "WAF autofix must NOT trigger when WAF node is not connected via graph edge"
    );

    // 3. Connected WAF edge + OAC node + S3 bucket -> both Open before, Pass after autofix.
    let fixable = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cf_fixable", title: "CF Fixable" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cf_1"
          label: "Web CDN"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
          metadata:
            oac_enabled: false
            waf_enabled: false
            price_class: "PriceClass_100"
        - id: "s3_origin"
          label: "Static Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { public_access_block: false, owner: "web" }
        - id: "oac_node"
          label: "S3 Origin Access Control"
          iac: { resource_type: "aws_cloudfront_origin_access_control", resource_name: "web_oac" }
          metadata: { origin_access_control: "oac-verified-77" }
        - id: "waf_edge"
          label: "Edge WAF"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "waf", kind: "service", slug: "aws-waf" }
          iac: { resource_type: "aws_wafv2_web_acl", resource_name: "edge_acl" }
      edges:
        - { id: "e_cf_s3", from: "cf_1", to: "s3_origin", relation: "traffic" }
        - { id: "e_cf_waf", from: "cf_1", to: "waf_edge", relation: "traffic" }
"#,
    )?;
    let patched1 = roundtrip_autofix(&fixable, "SEC-CLOUDFRONT-OAC-001", "cf_1")?;
    let patched2 = roundtrip_autofix(&patched1, "SEC-CLOUDFRONT-WAF-001", "cf_1")?;

    let cf = patched2.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "cf_1")
        .ok_or("missing cf_1")?;
    assert_eq!(
        cf.metadata.get("price_class"),
        Some(&serde_json::json!("PriceClass_100"))
    );
    assert_eq!(
        cf.metadata.get("origin_access_control"),
        Some(&serde_json::json!("oac-verified-77"))
    );
    assert_eq!(
        cf.metadata.get("waf_web_acl_id"),
        Some(&serde_json::json!("aws_wafv2_web_acl.edge_acl.arn"))
    );
    let s3 = patched2.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "s3_origin")
        .ok_or("missing s3_origin")?;
    assert_eq!(
        s3.metadata.get("public_access_block"),
        Some(&serde_json::json!(true))
    );
    assert_eq!(s3.metadata.get("owner"), Some(&serde_json::json!("web")));
    Ok(())
}

#[test]
fn ecs_and_eks_multiaz_rules_resolve_containers_subnets_and_metadata() -> TestResult {
    assert!(!is_autofix_supported("REL-ECS-MULTIAZ-001"));
    assert!(!is_autofix_supported("REL-EKS-MULTIAZ-001"));

    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "container_az", title: "Container Multi-AZ" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      containers:
        - id: "vpc_1"
          kind: "vpc"
          label: "Main VPC"
        - id: "az_1"
          kind: "availability_zone"
          label: "us-east-1a"
          parent: "vpc_1"
        - id: "az_2"
          kind: "availability_zone"
          label: "us-east-1b"
          parent: "vpc_1"
        - id: "sub_az1_a"
          kind: "private_subnet"
          label: "Priv 1A"
          parent: "az_1"
        - id: "sub_az1_b"
          kind: "private_subnet"
          label: "Priv 1A-2"
          parent: "az_1"
        - id: "sub_az2"
          kind: "private_subnet"
          label: "Priv 1B"
          parent: "az_2"
      nodes:
        - id: "ecs_pass"
          label: "ECS Pass"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ecs", kind: "service", slug: "amazon-elastic-container-service" }
          metadata:
            subnet_ids: ["sub_az1_a", "sub_az2"]
            desired_count: 2
        - id: "ecs_same_az_trap"
          label: "ECS Same AZ"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ecs", kind: "service", slug: "amazon-elastic-container-service" }
          metadata:
            subnet_ids: ["sub_az1_a", "sub_az1_b"]
            desired_count: 2
        - id: "ecs_single_desired"
          label: "ECS Desired 1"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ecs", kind: "service", slug: "amazon-elastic-container-service" }
          metadata: { az_count: 2, desired_count: 1 }
        - id: "ecs_unknown"
          label: "ECS Unknown"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ecs", kind: "service", slug: "amazon-elastic-container-service" }
        - id: "eks_pass"
          label: "EKS Pass"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eks", kind: "service", slug: "amazon-elastic-kubernetes-service" }
          metadata: { subnet_ids: ["sub_az1_a", "sub_az2"] }
        - id: "eks_single_az"
          label: "EKS Single AZ"
          parent: "sub_az1_a"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eks", kind: "service", slug: "amazon-elastic-kubernetes-service" }
        - id: "eks_unknown"
          label: "EKS Unknown"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eks", kind: "service", slug: "amazon-elastic-kubernetes-service" }
"#,
    )?;

    let rep = review_architecture(&doc, &ReviewOptions::default())?;
    assert!(find_rule_finding(&rep, "REL-ECS-MULTIAZ-001", Some("ecs_pass")).is_none());
    assert!(find_rule_finding(&rep, "REL-EKS-MULTIAZ-001", Some("eks_pass")).is_none());

    let same_az = find_rule_finding(&rep, "REL-ECS-MULTIAZ-001", Some("ecs_same_az_trap"))
        .ok_or("two subnets in same AZ must be Open")?;
    assert_eq!(same_az.status, FindingStatus::Open);

    let single_des = find_rule_finding(&rep, "REL-ECS-MULTIAZ-001", Some("ecs_single_desired"))
        .ok_or("desired_count=1 must be Open")?;
    assert_eq!(single_des.status, FindingStatus::Open);

    let ecs_unk = find_rule_finding(&rep, "REL-ECS-MULTIAZ-001", Some("ecs_unknown"))
        .ok_or("expected Unknown on ecs_unknown")?;
    assert_eq!(ecs_unk.status, FindingStatus::Unknown);

    let eks_open = find_rule_finding(&rep, "REL-EKS-MULTIAZ-001", Some("eks_single_az"))
        .ok_or("expected Open on eks_single_az")?;
    assert_eq!(eks_open.status, FindingStatus::Open);

    let eks_unk = find_rule_finding(&rep, "REL-EKS-MULTIAZ-001", Some("eks_unknown"))
        .ok_or("expected Unknown on eks_unknown")?;
    assert_eq!(eks_unk.status, FindingStatus::Unknown);
    Ok(())
}

#[test]
fn edge_cases_rag_bucket_not_hijacked_and_waf_oac_negative_gates() -> TestResult {
    // 1. Bedrock connected to a RAG S3 bucket (not marked as log/audit) must NOT hijack it for logging autofix.
    let rag_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "br_rag", title: "Bedrock RAG" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "br_rag"
          label: "Bedrock RAG"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
          metadata: { invocation_logging_enabled: false }
        - id: "s3_kb"
          label: "Knowledge Base Docs"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { public_access_block: true }
      edges:
        - { id: "e_kb", from: "br_rag", to: "s3_kb", relation: "data_read" }
"#,
    )?;
    let rep_rag = review_architecture(&rag_doc, &ReviewOptions::default())?;
    let log_f = find_rule_finding(&rep_rag, "OPS-BEDROCK-LOGGING-001", Some("br_rag"))
        .ok_or("expected Open OPS-BEDROCK-LOGGING-001")?;
    assert_eq!(log_f.status, FindingStatus::Open);
    assert!(
        !log_f.autofix_available,
        "must not hijack non-logging S3 KB bucket as Bedrock logging destination"
    );

    // 2. CloudFront with waf_enabled=false and NO WAF edge -> Open + autofix_available=false.
    //    CloudFront with OAC ref + S3 oac_bucket_policy=true -> Pass; missing S3 posture -> Unknown & non-autofixable.
    let cf_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cf_edges", title: "CF Edge Cases" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cf_pass_policy"
          label: "CF Policy Pass"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
          metadata:
            origin_access_control: "oac-policy-1"
            oac_enabled: true
            waf_enabled: false
        - id: "s3_policy_ok"
          label: "Policy Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { oac_bucket_policy: true }
        - id: "cf_s3_unknown"
          label: "CF S3 Unknown"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
          metadata: { selected_oac_id: "oac-2" }
        - id: "s3_bare"
          label: "Bare Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
      edges:
        - { id: "e1", from: "cf_pass_policy", to: "s3_policy_ok", relation: "traffic" }
        - { id: "e2", from: "cf_s3_unknown", to: "s3_bare", relation: "traffic" }
"#,
    )?;
    let rep_cf = review_architecture(&cf_doc, &ReviewOptions::default())?;
    assert!(find_rule_finding(&rep_cf, "SEC-CLOUDFRONT-OAC-001", Some("cf_pass_policy")).is_none());

    let waf_no_edge = find_rule_finding(&rep_cf, "SEC-CLOUDFRONT-WAF-001", Some("cf_pass_policy"))
        .ok_or("expected Open SEC-CLOUDFRONT-WAF-001")?;
    assert_eq!(waf_no_edge.status, FindingStatus::Open);
    assert!(!waf_no_edge.autofix_available);
    assert!(
        propose_finding_autofix(&cf_doc, &waf_no_edge.finding_id, &ReviewOptions::default())
            .is_err()
    );

    let oac_unk = find_rule_finding(&rep_cf, "SEC-CLOUDFRONT-OAC-001", Some("cf_s3_unknown"))
        .ok_or("expected Unknown SEC-CLOUDFRONT-OAC-001 when S3 posture missing")?;
    assert_eq!(oac_unk.status, FindingStatus::Unknown);
    assert!(!oac_unk.autofix_available);

    // 3. EKS with availability_zones list passes; az_count: 1 is Open.
    let eks_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "eks_az_list", title: "EKS AZ List" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "eks_list_pass"
          label: "EKS List"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eks", kind: "service", slug: "amazon-elastic-kubernetes-service" }
          metadata: { availability_zones: ["us-east-1a", "us-east-1b"] }
        - id: "eks_one"
          label: "EKS One"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eks", kind: "service", slug: "amazon-elastic-kubernetes-service" }
          metadata: { az_count: 1 }
"#,
    )?;
    let rep_eks = review_architecture(&eks_doc, &ReviewOptions::default())?;
    let eks_list_pass = find_rule_finding(&rep_eks, "REL-EKS-MULTIAZ-001", Some("eks_list_pass"));
    assert!(eks_list_pass.is_none());
    let f_one = find_rule_finding(&rep_eks, "REL-EKS-MULTIAZ-001", Some("eks_one"))
        .ok_or("expected Open REL-EKS-MULTIAZ-001")?;
    assert_eq!(f_one.status, FindingStatus::Open);

    // 4. Regression (#370): S3 with oac_bucket_policy=false (or non-CloudFront bucket_policy) and NO public_access_block
    //    must stay Unknown and refuse OAC autofix (rather than leaving SEC-CLOUDFRONT-OAC-001 Unknown after patch).
    let oac_false_policy = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cf_oac_false_policy", title: "CF OAC False Policy" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "cf_1"
          label: "CF"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
          metadata: { selected_oac_id: "oac-real-1" }
        - id: "s3_no_pab"
          label: "Bucket Without PAB"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { oac_bucket_policy: false }
        - id: "cf_2"
          label: "CF 2"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront" }
          metadata: { selected_oac_id: "oac-real-2" }
        - id: "s3_other_policy"
          label: "Bucket Other Policy"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          metadata: { bucket_policy: "deny-non-tls" }
      edges:
        - { id: "e1", from: "cf_1", to: "s3_no_pab", relation: "traffic" }
        - { id: "e2", from: "cf_2", to: "s3_other_policy", relation: "traffic" }
"#,
    )?;
    let rep_fp = review_architecture(&oac_false_policy, &ReviewOptions::default())?;
    for cf_id in ["cf_1", "cf_2"] {
        let f = find_rule_finding(&rep_fp, "SEC-CLOUDFRONT-OAC-001", Some(cf_id))
            .ok_or("expected Unknown SEC-CLOUDFRONT-OAC-001")?;
        assert_eq!(f.status, FindingStatus::Unknown);
        assert!(
            !f.autofix_available,
            "OAC autofix must be false when S3 lacks public_access_block and valid OAC bucket policy"
        );
        assert!(propose_finding_autofix(
            &oac_false_policy,
            &f.finding_id,
            &ReviewOptions::default()
        )
        .is_err());
    }
    Ok(())
}

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_iac::{
    generate_iac_bundle, generate_terraform_bundle, import_cloudformation_template,
    import_terraform_hcl, import_terraform_json, validate_hcl_files, HclSeverity, IacTargetFormat,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, EdgeRelation, FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde_json::{json, Value};

fn meta(pairs: Vec<(&str, Value)>) -> BTreeMap<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn svc_ref(entry_id: &str, category: &str, slug: &str) -> CatalogRef {
    CatalogRef {
        catalog_id: "aws-icons".to_string(),
        entry_id: entry_id.to_string(),
        kind: CatalogEntryKind::Service,
        category: Some(category.to_string()),
        slug: slug.to_string(),
        asset: None,
        service_entry_id: None,
        aliases: Vec::new(),
        catalog_content_hash: None,
    }
}

fn make_node(
    id: &str,
    label: &str,
    parent: &str,
    entry_id: &str,
    category: &str,
    slug: &str,
    metadata: BTreeMap<String, Value>,
) -> Node {
    Node {
        id: id.to_string(),
        kind: NodeKind::Service,
        label: label.to_string(),
        subtitle: None,
        parent: Some(parent.to_string()),
        catalog_ref: Some(svc_ref(entry_id, category, slug)),
        icon_ref: None,
        metadata,
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }
}

fn make_edge(id: &str, from: &str, to: &str, rel: EdgeRelation) -> Edge {
    Edge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        label: None,
        description: None,
        direction: EdgeDirection::OneWay,
        relation: Some(rel),
        style: None,
        iac_dependency: None,
        simulation_action: None,
    }
}

fn make_u10_doc() -> ArchitectureDocument {
    let containers = vec![
        Container {
            id: "aws_cloud".to_string(),
            kind: ContainerKind::AwsCloud,
            label: "AWS Cloud".to_string(),
            subtitle: None,
            parent: None,
            icon_ref: None,
            border_style: None,
            metadata: BTreeMap::new(),
            iac: None,
            aws_ref: None,
        },
        Container {
            id: "vpc_main".to_string(),
            kind: ContainerKind::Vpc,
            label: "Main VPC".to_string(),
            subtitle: None,
            parent: Some("aws_cloud".to_string()),
            icon_ref: None,
            border_style: None,
            metadata: meta(vec![("cidr_block", json!("10.20.0.0/16"))]),
            iac: None,
            aws_ref: None,
        },
        Container {
            id: "sub_priv_a".to_string(),
            kind: ContainerKind::PrivateSubnet,
            label: "Private A".to_string(),
            subtitle: None,
            parent: Some("vpc_main".to_string()),
            icon_ref: None,
            border_style: None,
            metadata: meta(vec![("availability_zone", json!("us-east-1a"))]),
            iac: None,
            aws_ref: None,
        },
        Container {
            id: "sub_priv_b".to_string(),
            kind: ContainerKind::PrivateSubnet,
            label: "Private B".to_string(),
            subtitle: None,
            parent: Some("vpc_main".to_string()),
            icon_ref: None,
            border_style: None,
            metadata: meta(vec![("availability_zone", json!("us-east-1b"))]),
            iac: None,
            aws_ref: None,
        },
        Container {
            id: "sub_pub_a".to_string(),
            kind: ContainerKind::PublicSubnet,
            label: "Public A".to_string(),
            subtitle: None,
            parent: Some("vpc_main".to_string()),
            icon_ref: None,
            border_style: None,
            metadata: meta(vec![("availability_zone", json!("us-east-1a"))]),
            iac: None,
            aws_ref: None,
        },
    ];

    let nodes = vec![
        make_node(
            "waf_edge",
            "Edge WAF",
            "aws_cloud",
            "service:security-identity:aws-waf",
            "security-identity",
            "aws-waf",
            meta(vec![("waf_scope", json!("CLOUDFRONT"))]),
        ),
        make_node(
            "cdn_main",
            "Web CDN",
            "aws_cloud",
            "service:networking-content-delivery:amazon-cloudfront",
            "networking-content-delivery",
            "amazon-cloudfront",
            meta(vec![
                ("oac_enabled", json!(true)),
                ("origin_access_control", json!("oac-web-origin")),
                ("waf_enabled", json!(true)),
            ]),
        ),
        make_node(
            "s3_assets",
            "Web Assets Bucket",
            "aws_cloud",
            "service:storage:amazon-simple-storage-service",
            "storage",
            "amazon-simple-storage-service",
            meta(vec![
                ("public_access_block", json!(true)),
                ("oac_bucket_policy", json!(true)),
            ]),
        ),
        make_node(
            "cognito_users",
            "User Auth Pool",
            "aws_cloud",
            "service:security-identity:amazon-cognito",
            "security-identity",
            "amazon-cognito",
            BTreeMap::new(),
        ),
        make_node(
            "apigw_main",
            "Public HTTP API",
            "aws_cloud",
            "service:networking-content-delivery:amazon-api-gateway",
            "networking-content-delivery",
            "amazon-api-gateway",
            meta(vec![
                ("authorizer_type", json!("COGNITO")),
                ("jwt_audience", json!(["app-client-1"])),
                ("throttling_rate_limit", json!(50)),
                ("throttling_burst_limit", json!(100)),
            ]),
        ),
        make_node(
            "bedrock_ai",
            "Bedrock Converse",
            "aws_cloud",
            "service:artificial-intelligence:amazon-bedrock",
            "artificial-intelligence",
            "amazon-bedrock",
            meta(vec![
                (
                    "inference_profile_arn",
                    json!("arn:aws:bedrock:us-east-1:123456789012:inference-profile/us.anthropic.claude-3-5-sonnet"),
                ),
                ("guardrails_enabled", json!(true)),
                ("guardrail_id", json!("bedrock-prod-guardrail")),
                ("invocation_logging_enabled", json!(true)),
                ("logging_destination", json!("/aws/bedrock/model-invocations")),
            ]),
        ),
        make_node(
            "eks_app",
            "EKS App Cluster",
            "sub_priv_a",
            "service:containers:amazon-elastic-kubernetes-service",
            "containers",
            "amazon-elastic-kubernetes-service",
            meta(vec![("desired_count", json!(2))]),
        ),
        make_node(
            "ecs_worker",
            "ECS Worker Cluster",
            "sub_priv_a",
            "service:containers:amazon-elastic-container-service",
            "containers",
            "amazon-elastic-container-service",
            meta(vec![("desired_count", json!(3))]),
        ),
    ];

    let edges = vec![
        make_edge("e_waf_cdn", "waf_edge", "cdn_main", EdgeRelation::Traffic),
        make_edge("e_cdn_s3", "cdn_main", "s3_assets", EdgeRelation::Traffic),
        make_edge(
            "e_api_cog",
            "apigw_main",
            "cognito_users",
            EdgeRelation::Auth,
        ),
    ];

    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: 1,
        meta: DocumentMeta {
            id: "u10_golden".to_string(),
            title: "U10 Golden Edge GenAI Container".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        profiles: DocumentProfiles::default(),
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Main".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers,
                nodes,
                edges,
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        }],
        extensions: BTreeMap::new(),
    }
}

#[test]
fn u10_terraform_golden_emit_validate_and_round_trip_import() -> Result<(), String> {
    let registry = CatalogRegistry::from_embedded().map_err(|e| e.to_string())?;
    let doc = make_u10_doc();
    let bundle = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .map_err(|e| e.to_string())?;

    let main_tf = bundle.files.get("main.tf").ok_or("missing main.tf")?;
    let sec_tf = bundle
        .files
        .get("security.tf")
        .ok_or("missing security.tf")?;
    assert!(!sec_tf.contains("'*'") && !sec_tf.contains("\"*\""));

    assert!(main_tf.contains("aws_cloudfront_origin_access_control"));
    assert!(main_tf.contains("signing_behavior") && main_tf.contains("\"always\""));
    assert!(main_tf.contains("origin_access_control_id"));
    assert!(main_tf.contains("web_acl_id"));
    assert!(main_tf.contains("aws_s3_bucket_public_access_block"));
    assert!(main_tf.contains("aws_s3_bucket_policy"));
    assert!(main_tf.contains("aws_apigatewayv2_authorizer"));
    assert!(main_tf.contains("aws_apigatewayv2_stage"));
    assert!(main_tf.contains("throttling_rate_limit  = 50"));
    assert!(main_tf.contains("throttling_burst_limit = 100"));
    assert!(main_tf.contains("aws_eks_node_group"));
    assert!(main_tf.contains("desired_size") && main_tf.contains("= 2"));
    assert!(main_tf.contains("aws_ecs_service"));
    assert!(main_tf.contains("desired_count") && main_tf.contains("= 3"));
    assert!(main_tf.contains("availability_zone") && main_tf.contains("\"us-east-1a\""));
    assert!(main_tf.contains("\"us-east-1b\""));

    assert!(sec_tf.contains("aws_bedrock_guardrail"));
    assert!(sec_tf.contains("aws_bedrock_model_invocation_logging_configuration"));

    let report = validate_hcl_files(&bundle.files);
    assert!(report.valid, "HCL errors: {:?}", report.diagnostics);
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == "IAC_CLOUDFRONT_S3_NO_OAC"
                || d.code == "IAC_APIGW_STAGE_NO_THROTTLING"),
        "Unexpected security warnings: {:?}",
        report.diagnostics
    );

    let imported = import_terraform_hcl("u10-roundtrip", &bundle.files);
    if let Some(hcl_val) = &imported.validation {
        assert!(
            hcl_val.valid,
            "Imported HCL invalid: {:?}",
            hcl_val.diagnostics
        );
    }
    let arch_report = ArchitectureValidator::new(&registry)
        .validate(&imported.document, ValidatorOptions::default());
    let errs: Vec<_> = arch_report.errors().collect();
    assert!(
        errs.is_empty(),
        "ArchitectureValidator errors on imported doc: {:?}",
        errs
    );

    let nodes = &imported.document.pages[0].topology.nodes;
    let cf = nodes
        .iter()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-cloudfront")
        })
        .ok_or("missing imported cloudfront")?;
    assert_eq!(cf.metadata.get("oac_enabled"), Some(&json!(true)));
    assert!(cf.metadata.contains_key("origin_access_control"));
    assert!(cf.metadata.contains_key("waf_web_acl_id"));

    let s3 = nodes
        .iter()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-simple-storage-service")
        })
        .ok_or("missing imported s3")?;
    assert_eq!(s3.metadata.get("public_access_block"), Some(&json!(true)));
    assert_eq!(s3.metadata.get("oac_bucket_policy"), Some(&json!(true)));

    let api = nodes
        .iter()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-api-gateway")
        })
        .ok_or("missing imported apigw")?;
    assert_eq!(api.metadata.get("authorizer_type"), Some(&json!("COGNITO")));
    assert_eq!(
        api.metadata.get("throttling_rate_limit"),
        Some(&json!(50.0))
    );
    assert_eq!(
        api.metadata.get("throttling_burst_limit"),
        Some(&json!(100))
    );

    let bedrock = nodes
        .iter()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-bedrock")
        })
        .ok_or("missing imported bedrock")?;
    assert!(
        bedrock.iac.is_none(),
        "Imported Bedrock workload node must not carry aws_bedrock_guardrail iac.resource_type"
    );
    assert_ne!(
        bedrock.metadata.get("terraform_type"),
        Some(&json!("aws_bedrock_guardrail"))
    );
    assert!(bedrock.metadata.contains_key("terraform_address"));
    assert_eq!(
        bedrock.metadata.get("guardrails_enabled"),
        Some(&json!(true))
    );
    assert!(bedrock.metadata.contains_key("guardrail_id"));
    assert_eq!(
        bedrock.metadata.get("invocation_logging_enabled"),
        Some(&json!(true))
    );
    assert_eq!(
        bedrock.metadata.get("logging_destination"),
        Some(&json!("/aws/bedrock/model-invocations"))
    );

    let eks = nodes
        .iter()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-elastic-kubernetes-service")
        })
        .ok_or("missing imported eks")?;
    assert_eq!(eks.metadata.get("desired_count"), Some(&json!(2)));
    assert_eq!(eks.metadata.get("az_count"), Some(&json!(2)));

    let ecs = nodes
        .iter()
        .find(|n| n.metadata.get("terraform_type") == Some(&json!("aws_ecs_cluster")))
        .ok_or("missing imported ecs cluster")?;
    assert_eq!(ecs.metadata.get("desired_count"), Some(&json!(3)));
    assert_eq!(ecs.metadata.get("az_count"), Some(&json!(2)));

    let re_exported = generate_terraform_bundle(
        &imported.document,
        &registry,
        None,
        ValidatorOptions::default(),
    )
    .map_err(|e| e.to_string())?;
    assert!(
        !re_exported
            .files
            .get("main.tf")
            .is_some_and(|m| m.contains("aws_bedrock_guardrail")),
        "Re-exported main.tf must not emit duplicate bedrock_guardrail stub"
    );
    assert!(re_exported
        .files
        .get("security.tf")
        .is_some_and(|s| s.contains("aws_bedrock_guardrail")));
    Ok(())
}

#[test]
fn u10_cfn_and_cdk_parity_plus_cfn_round_trip_import() -> Result<(), String> {
    let registry = CatalogRegistry::from_embedded().map_err(|e| e.to_string())?;
    let doc = make_u10_doc();

    let cfn = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )
    .map_err(|e| e.to_string())?;
    let yaml = cfn
        .files
        .get("template.yaml")
        .ok_or("missing template.yaml")?;
    assert!(yaml.contains("AWS::CloudFront::OriginAccessControl"));
    assert!(yaml.contains("WebACLId"));
    assert!(yaml.contains("AWS::S3::BucketPolicy"));
    assert!(yaml.contains("AWS::ApiGatewayV2::Authorizer"));
    assert!(yaml.contains("AWS::ApiGatewayV2::Stage"));
    assert!(yaml.contains("DefaultRouteSettings"));
    assert!(yaml.contains("AWS::Bedrock::Guardrail"));
    assert!(yaml.contains("AWS::EKS::Cluster"));
    assert!(yaml.contains("AWS::EKS::Nodegroup"));
    assert!(yaml.contains("AWS::ECS::Service"));
    assert!(cfn
        .warnings
        .iter()
        .any(|w| w.code == "IAC_CFN_BEDROCK_LOGGING_UNSUPPORTED"));

    let cfn_imported =
        import_cloudformation_template("u10-cfn", yaml).map_err(|e| e.to_string())?;
    let cfn_arch = ArchitectureValidator::new(&registry)
        .validate(&cfn_imported.document, ValidatorOptions::default());
    let cfn_errs: Vec<_> = cfn_arch.errors().collect();
    assert!(cfn_errs.is_empty(), "CFN import errors: {:?}", cfn_errs);
    let cfn_nodes = &cfn_imported.document.pages[0].topology.nodes;
    let cfn_cf = cfn_nodes
        .iter()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-cloudfront")
        })
        .ok_or("missing cfn cloudfront")?;
    assert_eq!(cfn_cf.metadata.get("oac_enabled"), Some(&json!(true)));
    assert!(cfn_cf.metadata.contains_key("waf_web_acl_id"));

    let cfn_api = cfn_nodes
        .iter()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-api-gateway")
        })
        .ok_or("missing cfn apigw")?;
    assert_eq!(
        cfn_api.metadata.get("authorizer_type"),
        Some(&json!("COGNITO"))
    );
    assert_eq!(
        cfn_api.metadata.get("throttling_rate_limit"),
        Some(&json!(50.0))
    );
    assert_eq!(
        cfn_api.metadata.get("throttling_burst_limit"),
        Some(&json!(100))
    );
    let cfn_bedrock = cfn_nodes
        .iter()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-bedrock")
        })
        .ok_or("missing cfn bedrock")?;
    assert!(cfn_bedrock.iac.is_none());
    assert!(cfn_bedrock.metadata.contains_key("cfn_logical_id"));
    assert_ne!(
        cfn_bedrock.metadata.get("cfn_resource_type"),
        Some(&json!("AWS::Bedrock::Guardrail"))
    );
    assert_eq!(
        cfn_bedrock.metadata.get("guardrails_enabled"),
        Some(&json!(true))
    );

    let cdk = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CdkTypeScript,
        ValidatorOptions::default(),
    )
    .map_err(|e| e.to_string())?;
    let stack = cdk
        .files
        .get("lib/architecture-stack.ts")
        .ok_or("missing stack ts")?;
    assert!(!stack.contains("'*'") && !stack.contains("\"*\""));
    assert!(stack.contains("CfnOriginAccessControl"));
    assert!(stack.contains("webAclId"));
    assert!(stack.contains("CfnAuthorizer"));
    assert!(stack.contains("CfnStage"));
    assert!(stack.contains("defaultRouteSettings"));
    assert!(stack.contains("CfnGuardrail"));
    assert!(stack.contains("PRIVATE_WITH_EGRESS"));
    assert!(stack.contains("desiredSize: 2"));
    assert!(stack.contains("desiredCount: 3"));
    assert!(cdk
        .warnings
        .iter()
        .any(|w| w.code == "IAC_CDK_BEDROCK_LOGGING_UNSUPPORTED"));
    Ok(())
}

#[test]
fn u10_never_fabricates_incomplete_evidence_and_hcl_validator_flags_insecure_edge(
) -> Result<(), String> {
    let registry = CatalogRegistry::from_embedded().map_err(|e| e.to_string())?;
    let mut doc = make_u10_doc();
    let page = &mut doc.pages[0];
    page.topology.containers.retain(|c| c.id != "sub_priv_b");
    page.topology.edges.clear();
    for n in &mut page.topology.nodes {
        match n.id.as_str() {
            "bedrock_ai" => {
                n.metadata = meta(vec![
                    ("guardrails_enabled", json!(true)),
                    ("guardrail_id", json!("placeholder")),
                    ("invocation_logging_enabled", json!(true)),
                ]);
            }
            "apigw_main" => {
                n.metadata = meta(vec![
                    ("authorizer_type", json!("JWT")),
                    ("throttling_enabled", json!(true)),
                ]);
            }
            "cdn_main" => {
                n.metadata = meta(vec![("waf_enabled", json!(true))]);
            }
            _ => {}
        }
    }

    let bundle = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .map_err(|e| e.to_string())?;
    let sec_tf = bundle
        .files
        .get("security.tf")
        .map(String::as_str)
        .unwrap_or("");
    let main_tf = bundle.files.get("main.tf").ok_or("missing main.tf")?;
    assert!(!sec_tf.contains("aws_bedrock_guardrail"));
    assert!(!sec_tf.contains("aws_bedrock_model_invocation_logging_configuration"));
    assert!(!main_tf.contains("throttling_rate_limit = 1000"));
    assert!(!main_tf.contains("aws_apigatewayv2_authorizer"));
    assert!(!main_tf.contains("web_acl_id"));

    let codes: Vec<&str> = bundle.warnings.iter().map(|w| w.code.as_str()).collect();
    assert!(codes.contains(&"IAC_BEDROCK_GUARDRAIL_INCOMPLETE"));
    assert!(codes.contains(&"IAC_BEDROCK_LOGGING_INCOMPLETE"));
    assert!(codes.contains(&"IAC_APIGW_AUTHORIZER_INCOMPLETE"));
    assert!(codes.contains(&"IAC_APIGW_THROTTLING_INCOMPLETE"));
    assert!(codes.contains(&"IAC_CLOUDFRONT_WAF_INCOMPLETE"));
    assert!(codes.contains(&"IAC_CONTAINER_MULTIAZ_INCOMPLETE"));

    let mut raw_files = BTreeMap::new();
    raw_files.insert(
        "main.tf".to_string(),
        r#"
resource "aws_s3_bucket" "web" {
  bucket = "my-web-bucket"
}
resource "aws_cloudfront_distribution" "cdn" {
  enabled = true
  origin {
    domain_name = aws_s3_bucket.web.bucket_regional_domain_name
    origin_id   = "s3"
  }
}
resource "aws_apigatewayv2_api" "api" {
  name          = "http"
  protocol_type = "HTTP"
}
resource "aws_apigatewayv2_stage" "default" {
  api_id = aws_apigatewayv2_api.api.id
  name   = "$default"
}
"#
        .to_string(),
    );
    let report = validate_hcl_files(&raw_files);
    assert!(report.valid);
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == "IAC_CLOUDFRONT_S3_NO_OAC" && d.severity == HclSeverity::Warning));
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == "IAC_APIGW_STAGE_NO_THROTTLING" && d.severity == HclSeverity::Warning));
    Ok(())
}

#[test]
fn u10_tf_json_importer_preserves_canonical_edge_genai_container_keys() -> Result<(), String> {
    let tf_json = r#"{
      "values": {
        "root_module": {
          "resources": [
            {
              "address": "aws_cloudfront_distribution.cdn",
              "type": "aws_cloudfront_distribution",
              "name": "cdn",
              "values": {
                "origin_access_control_id": "E1OACMAIN",
                "web_acl_id": "arn:aws:wafv2:us-east-1:123:global/webacl/edge/1"
              }
            },
            {
              "address": "aws_eks_cluster.app",
              "type": "aws_eks_cluster",
              "name": "app",
              "values": {
                "az_count": 2,
                "desired_count": 3,
                "subnet_ids": ["subnet-1", "subnet-2"]
              }
            },
            {
              "address": "aws_bedrock_guardrail.safety",
              "type": "aws_bedrock_guardrail",
              "name": "safety",
              "values": {
                "guardrail_id": "prod-gr",
                "guardrails_enabled": true
              }
            }
          ]
        }
      }
    }"#;
    let preview = import_terraform_json("tfstate-u10", tf_json).map_err(|e| e.to_string())?;
    let nodes = &preview.document.pages[0].topology.nodes;
    let cf = nodes
        .iter()
        .find(|n| n.metadata.get("terraform_type") == Some(&json!("aws_cloudfront_distribution")))
        .ok_or("missing cf json")?;
    assert_eq!(
        cf.metadata.get("origin_access_control"),
        Some(&json!("E1OACMAIN"))
    );
    assert_eq!(cf.metadata.get("oac_enabled"), Some(&json!(true)));
    assert_eq!(
        cf.metadata.get("waf_web_acl_id"),
        Some(&json!("arn:aws:wafv2:us-east-1:123:global/webacl/edge/1"))
    );
    let eks = nodes
        .iter()
        .find(|n| n.metadata.get("terraform_type") == Some(&json!("aws_eks_cluster")))
        .ok_or("missing eks json")?;
    assert_eq!(eks.metadata.get("az_count"), Some(&json!(2)));
    assert_eq!(eks.metadata.get("desired_count"), Some(&json!(3)));
    let br = nodes
        .iter()
        .find(|n| {
            n.metadata.get("terraform_address") == Some(&json!("aws_bedrock_guardrail.safety"))
        })
        .ok_or("missing bedrock guardrail json")?;
    assert!(br.iac.is_none());
    assert!(!br.metadata.contains_key("terraform_type"));
    assert_eq!(br.metadata.get("guardrail_id"), Some(&json!("prod-gr")));
    Ok(())
}

//! AWS catalog-to-Terraform resource type resolution and topology hierarchy lookups.

use std::collections::BTreeMap;

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::model::{
    ArchitecturePage, AwsResourceRef, CatalogEntryKind, CatalogRef, ContainerIacSlot, Node,
    NodeIacSlot, NodeKind,
};
use p2a_schema::{Container, ContainerKind};
use serde_json::Value;

use crate::hcl_emit::hcl_ident;
use crate::types::IacWarning;

/// Resolved Terraform node addresses, resource types, and unmapped node diagnostics.
pub(crate) struct NodeMappingResult {
    pub(crate) node_tf_type: BTreeMap<String, String>,
    pub(crate) unmapped_ids: Vec<String>,
    pub(crate) warnings: Vec<IacWarning>,
}

/// Pre-registers all mapped node resource addresses so `depends_on` resolves cleanly across edges.
pub(crate) fn resolve_node_mappings(
    page: &ArchitecturePage,
    registry: &CatalogRegistry,
    tf_ref_by_element: &mut BTreeMap<String, String>,
) -> NodeMappingResult {
    let mut node_tf_type = BTreeMap::new();
    let mut unmapped_ids = Vec::new();
    let mut warnings = Vec::new();

    for node in &page.topology.nodes {
        let explicit = node.iac.as_ref().and_then(|s| s.resource_type.clone());
        let curated =
            node.catalog_ref
                .as_ref()
                .and_then(|cref| match registry.rule_for(&cref.entry_id) {
                    ResolvedRule::Curated(rule) => rule.terraform_resource.clone(),
                    ResolvedRule::Fallback(_) => None,
                });
        let inferred = node
            .catalog_ref
            .as_ref()
            .and_then(|cref| infer_terraform_resource_by_slug(&cref.slug))
            .map(str::to_string);

        if let Some(tf_type) = explicit.or(curated).or(inferred) {
            let ident = node
                .iac
                .as_ref()
                .and_then(|s| s.resource_name.as_deref())
                .map(hcl_ident)
                .unwrap_or_else(|| hcl_ident(&node.id));
            let addr = format!("{tf_type}.{ident}");
            tf_ref_by_element.insert(node.id.clone(), addr);
            node_tf_type.insert(node.id.clone(), tf_type);
        } else {
            unmapped_ids.push(node.id.clone());
            warnings.push(IacWarning {
                code: "IAC_UNSUPPORTED_RESOURCE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "node '{}' has no curated Terraform resource template; omitted from main.tf",
                    node.id
                ),
            });
        }
    }

    NodeMappingResult {
        node_tf_type,
        unmapped_ids,
        warnings,
    }
}

pub(crate) fn find_ancestor_vpc<'a>(
    parent: &'a Option<String>,
    containers: &'a [Container],
) -> Option<&'a str> {
    let mut cur = parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|c| c.id == id)?;
        if found.kind == ContainerKind::Vpc {
            return Some(found.id.as_str());
        }
        cur = found.parent.as_deref();
    }
    None
}

/// Infers the canonical Terraform `aws_*` resource type from a catalog service slug or alias.
pub fn infer_terraform_resource_by_slug(raw_slug: &str) -> Option<&'static str> {
    let s = raw_slug.to_ascii_lowercase();
    const PATTERNS: &[(&[&str], &str)] = &[
        (&["cloudfront"], "aws_cloudfront_distribution"),
        (
            &[
                "load-balancer",
                "load_balancer",
                "load-balancing",
                "load_balancing",
                "alb",
                "nlb",
                "elb",
            ],
            "aws_lb",
        ),
        (
            &["api-gateway", "api_gateway", "apigateway"],
            "aws_apigatewayv2_api",
        ),
        (&["aurora"], "aws_rds_cluster"),
        (&["rds", "relational-database"], "aws_db_instance"),
        (
            &["elasticache", "redis", "memcached"],
            "aws_elasticache_replication_group",
        ),
        (
            &["internet-gateway", "internet_gateway"],
            "aws_internet_gateway",
        ),
        (&["nat-gateway", "nat_gateway"], "aws_nat_gateway"),
        (
            &["vpc-endpoint", "vpc_endpoint", "vpc-endpoints"],
            "aws_vpc_endpoint",
        ),
        (
            &["transit-gateway", "transit_gateway"],
            "aws_ec2_transit_gateway",
        ),
        (
            &["virtual-private-cloud", "virtual_private_cloud"],
            "aws_vpc",
        ),
        (&["identity-and-access-management", "iam"], "aws_iam_role"),
        (
            &["simple-storage-service", "simple_storage_service"],
            "aws_s3_bucket",
        ),
        (&["dynamodb"], "aws_dynamodb_table"),
        (
            &["simple-queue-service", "simple_queue_service"],
            "aws_sqs_queue",
        ),
        (
            &["simple-notification-service", "simple_notification_service"],
            "aws_sns_topic",
        ),
        (&["lambda"], "aws_lambda_function"),
        (&["ecs-service", "ecs_service"], "aws_ecs_service"),
        (&["fargate"], "aws_ecs_task_definition"),
        (
            &["elastic-container-service", "elastic_container_service"],
            "aws_ecs_cluster",
        ),
        (
            &["elastic-kubernetes-service", "elastic_kubernetes_service"],
            "aws_eks_cluster",
        ),
        (
            &["elastic-container-registry", "elastic_container_registry"],
            "aws_ecr_repository",
        ),
        (&["ec2"], "aws_instance"),
        (&["route-53", "route_53", "route53"], "aws_route53_zone"),
        (&["waf"], "aws_wafv2_web_acl"),
        (&["cognito"], "aws_cognito_user_pool"),
        (&["appsync"], "aws_appsync_graphql_api"),
        (&["amplify"], "aws_amplify_app"),
        (&["codebuild"], "aws_codebuild_project"),
        (&["codepipeline"], "aws_codepipeline"),
        (&["codedeploy"], "aws_codedeploy_app"),
        (&["opensearch", "elasticsearch"], "aws_opensearch_domain"),
        (&["neptune"], "aws_neptune_cluster"),
        (&["documentdb", "docdb"], "aws_docdb_cluster"),
        (
            &["aws-config", "aws_config"],
            "aws_config_configuration_recorder",
        ),
        (&["cloudtrail"], "aws_cloudtrail"),
        (
            &["aws-msk", "aws_msk", "managed-streaming"],
            "aws_msk_cluster",
        ),
        (&["redshift"], "aws_redshift_cluster"),
        (&["aws-batch", "aws_batch"], "aws_batch_compute_environment"),
        (&["aws-backup", "aws_backup"], "aws_backup_vault"),
        (
            &[
                "aws-ssm",
                "aws_ssm",
                "systems-manager",
                "systems_manager",
                "parameter-store",
                "parameter_store",
            ],
            "aws_ssm_parameter",
        ),
        (&["eventbridge"], "aws_cloudwatch_event_bus"),
        (
            &["step-functions", "step_functions"],
            "aws_sfn_state_machine",
        ),
        (
            &[
                "cloudwatch-alarm",
                "cloudwatch_alarm",
                "metric-alarm",
                "metric_alarm",
                "cloudwatch-metric-alarm",
            ],
            "aws_cloudwatch_metric_alarm",
        ),
        (&["cloudwatch"], "aws_cloudwatch_log_group"),
        (&["kms", "key-management"], "aws_kms_key"),
        (
            &["secrets-manager", "secrets_manager", "secretsmanager"],
            "aws_secretsmanager_secret",
        ),
        (&["firehose"], "aws_kinesis_firehose_delivery_stream"),
        (&["kinesis"], "aws_kinesis_stream"),
        (&["efs"], "aws_efs_file_system"),
        (&["elastic-block-store", "amazon-ebs"], "aws_ebs_volume"),
        (&["amazon-fsx", "aws-fsx"], "aws_fsx_lustre_file_system"),
        (&["athena"], "aws_athena_workgroup"),
        (&["glue"], "aws_glue_catalog_database"),
        (
            &["cost-and-usage-report", "cost_and_usage_report"],
            "aws_cur_report_definition",
        ),
        (
            &["simple-email-service", "simple_email_service", "amazon-ses"],
            "aws_ses_domain_identity",
        ),
        (
            &["certificate-manager", "certificate_manager", "aws-acm"],
            "aws_acm_certificate",
        ),
        (&["aws-shield", "aws_shield"], "aws_shield_protection"),
        (&["guardduty"], "aws_guardduty_detector"),
        (
            &["amazon-inspector", "aws-inspector"],
            "aws_inspector2_enabler",
        ),
        (&["x-ray", "x_ray", "xray"], "aws_xray_sampling_rule"),
        (
            &["auto-scaling", "auto_scaling", "autoscaling"],
            "aws_autoscaling_group",
        ),
        (&["beanstalk"], "aws_elastic_beanstalk_application"),
        (&["direct-connect", "direct_connect"], "aws_dx_connection"),
        (&["amazon-emr", "aws-emr"], "aws_emr_cluster"),
        (&["sagemaker"], "aws_sagemaker_notebook_instance"),
        (&["bedrock"], "aws_bedrock_custom_model"),
        (&["aws-iot", "iot-core", "iot_core"], "aws_iot_thing"),
        (&["amazon-mq", "amazon_mq"], "aws_mq_broker"),
        (&["aws-budgets", "aws_budgets"], "aws_budgets_budget"),
        (
            &["security-hub", "security_hub", "securityhub"],
            "aws_securityhub_account",
        ),
    ];
    const EXACT_MATCHES: &[(&str, &str)] = &[
        ("igw", "aws_internet_gateway"),
        ("nat", "aws_nat_gateway"),
        ("vpce", "aws_vpc_endpoint"),
        ("vpc", "aws_vpc"),
        ("tgw", "aws_ec2_transit_gateway"),
        ("s3", "aws_s3_bucket"),
        ("ddb", "aws_dynamodb_table"),
        ("sqs", "aws_sqs_queue"),
        ("sns", "aws_sns_topic"),
        ("ecs", "aws_ecs_cluster"),
        ("eks", "aws_eks_cluster"),
        ("ecr", "aws_ecr_repository"),
        ("apigw", "aws_apigatewayv2_api"),
        ("sfn", "aws_sfn_state_machine"),
        ("config", "aws_config_configuration_recorder"),
        ("msk", "aws_msk_cluster"),
        ("batch", "aws_batch_compute_environment"),
        ("backup", "aws_backup_vault"),
        ("ssm", "aws_ssm_parameter"),
        ("cur", "aws_cur_report_definition"),
        ("ebs", "aws_ebs_volume"),
        ("fsx", "aws_fsx_lustre_file_system"),
        ("ses", "aws_ses_domain_identity"),
        ("acm", "aws_acm_certificate"),
        ("shield", "aws_shield_protection"),
        ("inspector", "aws_inspector2_enabler"),
        ("asg", "aws_autoscaling_group"),
        ("emr", "aws_emr_cluster"),
        ("iot", "aws_iot_thing"),
        ("mq", "aws_mq_broker"),
        ("budgets", "aws_budgets_budget"),
    ];

    if let Some((_, tf)) = EXACT_MATCHES.iter().find(|(exact, _)| s == *exact) {
        return Some(tf);
    }
    for (needles, tf) in PATTERNS {
        if needles.iter().any(|n| s.contains(n)) {
            return Some(tf);
        }
    }
    None
}

/// Shared catalog descriptor for offline Terraform / CloudFormation resource imports.
#[derive(Clone)]
pub(crate) struct ImportedNodeSpec {
    pub(crate) slug: &'static str,
    pub(crate) entry_id: &'static str,
    pub(crate) category: &'static str,
    pub(crate) kind: NodeKind,
}

pub(crate) fn build_root_cloud_container(label: &str, source_id: &str) -> Container {
    Container {
        id: "aws_cloud".to_string(),
        kind: ContainerKind::AwsCloud,
        label: label.to_string(),
        subtitle: Some(source_id.to_string()),
        parent: None,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }
}

pub(crate) fn build_imported_container(
    id: String,
    kind: ContainerKind,
    label: &str,
    resource_type: &str,
    metadata: BTreeMap<String, Value>,
    aws_ref: Option<AwsResourceRef>,
) -> Container {
    Container {
        id,
        kind,
        label: label.to_string(),
        subtitle: Some(resource_type.to_string()),
        parent: Some("aws_cloud".to_string()),
        icon_ref: None,
        border_style: None,
        metadata,
        iac: Some(ContainerIacSlot {
            resource_type: Some(resource_type.to_string()),
            resource_name: Some(label.to_string()),
            custom_args: BTreeMap::new(),
        }),
        aws_ref,
    }
}

pub(crate) fn build_imported_node(
    id: String,
    spec: ImportedNodeSpec,
    label: &str,
    resource_type: &str,
    metadata: BTreeMap<String, Value>,
    aws_ref: Option<AwsResourceRef>,
) -> Node {
    Node {
        id,
        kind: spec.kind,
        label: label.to_string(),
        subtitle: Some(resource_type.to_string()),
        parent: Some("aws_cloud".to_string()),
        catalog_ref: Some(CatalogRef {
            catalog_id: "aws-icons".to_string(),
            entry_id: spec.entry_id.to_string(),
            kind: CatalogEntryKind::Service,
            category: Some(spec.category.to_string()),
            slug: spec.slug.to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata,
        iac: Some(NodeIacSlot {
            resource_type: Some(resource_type.to_string()),
            resource_name: Some(label.to_string()),
            custom_args: BTreeMap::new(),
        }),
        pricing: None,
        simulation: None,
        aws_ref,
        custom_data: BTreeMap::new(),
    }
}

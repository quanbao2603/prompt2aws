use super::static_props::meta;
use super::{
    AwsResourceDescriptor, AwsResourceKey, IamDefaultActions, ResourceKindClass, BASE_DESCRIPTOR,
};

pub(super) const COMPANION_DESCRIPTORS: &[AwsResourceDescriptor] = &[
    AwsResourceDescriptor {
        key: AwsResourceKey::FirehoseDeliveryStream,
        catalog_slug: "amazon-kinesis-firehose",
        tf_type: "aws_kinesis_firehose_delivery_stream",
        slug_patterns: &["firehose"],
        slug_match_order: 500,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["firehose:PutRecord", "firehose:PutRecordBatch"],
            write_actions: &["firehose:PutRecord", "firehose:PutRecordBatch"],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::KinesisStream,
        catalog_slug: "amazon-kinesis",
        tf_type: "aws_kinesis_stream",
        cfn_type: Some("AWS::Kinesis::Stream"),
        slug_patterns: &["kinesis"],
        slug_match_order: 510,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &[
                "kinesis:PutRecord",
                "kinesis:GetRecords",
                "kinesis:GetShardIterator",
            ],
            write_actions: &[
                "kinesis:PutRecord",
                "kinesis:GetRecords",
                "kinesis:GetShardIterator",
            ],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::EfsFileSystem,
        catalog_slug: "amazon-efs",
        catalog_meta: meta("amazon-efs", "service:storage:amazon-efs", "storage"),
        tf_type: "aws_efs_file_system",
        cfn_type: Some("AWS::EFS::FileSystem"),
        slug_patterns: &["efs"],
        slug_match_order: 520,
        tf_resource_importable: true,
        cfn_importable: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::EbsVolume,
        catalog_slug: "amazon-ebs",
        tf_type: "aws_ebs_volume",
        slug_exact_aliases: &["ebs"],
        slug_patterns: &["elastic-block-store", "amazon-ebs"],
        slug_match_order: 530,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::FsxLustreFileSystem,
        catalog_slug: "amazon-fsx",
        tf_type: "aws_fsx_lustre_file_system",
        slug_exact_aliases: &["fsx"],
        slug_patterns: &["amazon-fsx", "aws-fsx"],
        slug_match_order: 540,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::AthenaWorkgroup,
        catalog_slug: "amazon-athena",
        tf_type: "aws_athena_workgroup",
        cfn_type: Some("AWS::Athena::WorkGroup"),
        slug_patterns: &["athena"],
        slug_match_order: 550,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &[
                "athena:StartQueryExecution",
                "athena:GetQueryExecution",
                "athena:GetQueryResults",
            ],
            write_actions: &[
                "athena:StartQueryExecution",
                "athena:GetQueryExecution",
                "athena:GetQueryResults",
            ],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::GlueCatalogDatabase,
        catalog_slug: "aws-glue",
        tf_type: "aws_glue_catalog_database",
        cfn_type: Some("AWS::Glue::Database"),
        slug_patterns: &["glue"],
        slug_match_order: 560,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CurReportDefinition,
        catalog_slug: "aws-cost-and-usage-report",
        tf_type: "aws_cur_report_definition",
        slug_exact_aliases: &["cur"],
        slug_patterns: &["cost-and-usage-report", "cost_and_usage_report"],
        slug_match_order: 570,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::SesDomainIdentity,
        catalog_slug: "amazon-ses",
        tf_type: "aws_ses_domain_identity",
        slug_exact_aliases: &["ses"],
        slug_patterns: &["simple-email-service", "simple_email_service", "amazon-ses"],
        slug_match_order: 580,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::AcmCertificate,
        catalog_slug: "aws-acm",
        tf_type: "aws_acm_certificate",
        slug_exact_aliases: &["acm"],
        slug_patterns: &["certificate-manager", "certificate_manager", "aws-acm"],
        slug_match_order: 590,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::ShieldProtection,
        catalog_slug: "aws-shield",
        tf_type: "aws_shield_protection",
        slug_exact_aliases: &["shield"],
        slug_patterns: &["aws-shield", "aws_shield"],
        slug_match_order: 600,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::GuardDutyDetector,
        catalog_slug: "amazon-guardduty",
        tf_type: "aws_guardduty_detector",
        slug_patterns: &["guardduty"],
        slug_match_order: 610,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::Inspector2Enabler,
        catalog_slug: "amazon-inspector",
        tf_type: "aws_inspector2_enabler",
        slug_exact_aliases: &["inspector"],
        slug_patterns: &["amazon-inspector", "aws-inspector"],
        slug_match_order: 620,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::XraySamplingRule,
        catalog_slug: "aws-x-ray",
        tf_type: "aws_xray_sampling_rule",
        slug_patterns: &["x-ray", "x_ray", "xray"],
        slug_match_order: 630,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::AutoScalingGroup,
        catalog_slug: "auto-scaling",
        tf_type: "aws_autoscaling_group",
        slug_exact_aliases: &["asg"],
        slug_patterns: &["auto-scaling", "auto_scaling", "autoscaling"],
        slug_match_order: 640,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::ElasticBeanstalkApp,
        catalog_slug: "elastic-beanstalk",
        tf_type: "aws_elastic_beanstalk_application",
        slug_patterns: &["beanstalk"],
        slug_match_order: 650,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DirectConnectConnection,
        catalog_slug: "direct-connect",
        tf_type: "aws_dx_connection",
        slug_patterns: &["direct-connect", "direct_connect"],
        slug_match_order: 660,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::EmrCluster,
        catalog_slug: "amazon-emr",
        tf_type: "aws_emr_cluster",
        slug_exact_aliases: &["emr"],
        slug_patterns: &["amazon-emr", "aws-emr"],
        slug_match_order: 670,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::SageMakerNotebook,
        catalog_slug: "amazon-sagemaker",
        tf_type: "aws_sagemaker_notebook_instance",
        slug_patterns: &["sagemaker"],
        slug_match_order: 680,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::IotThing,
        catalog_slug: "aws-iot",
        tf_type: "aws_iot_thing",
        slug_exact_aliases: &["iot"],
        slug_patterns: &["aws-iot", "iot-core", "iot_core"],
        slug_match_order: 710,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::MqBroker,
        catalog_slug: "amazon-mq",
        tf_type: "aws_mq_broker",
        slug_exact_aliases: &["mq"],
        slug_patterns: &["amazon-mq", "amazon_mq"],
        slug_match_order: 720,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::BudgetsBudget,
        catalog_slug: "aws-budgets",
        tf_type: "aws_budgets_budget",
        slug_exact_aliases: &["budgets"],
        slug_patterns: &["aws-budgets", "aws_budgets"],
        slug_match_order: 730,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::SecurityHubAccount,
        catalog_slug: "aws-security-hub",
        tf_type: "aws_securityhub_account",
        slug_patterns: &["security-hub", "security_hub", "securityhub"],
        slug_match_order: 740,
        ..BASE_DESCRIPTOR
    },
    // Companion & wiring resources
    AwsResourceDescriptor {
        key: AwsResourceKey::EventTarget,
        tf_type: "aws_cloudwatch_event_target",
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::IamRolePolicy,
        tf_type: "aws_iam_role_policy",
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        is_iam_family: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::IamRolePolicyAttachment,
        tf_type: "aws_iam_role_policy_attachment",
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        is_iam_family: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CloudFrontOac,
        tf_type: "aws_cloudfront_origin_access_control",
        cfn_type: Some("AWS::CloudFront::OriginAccessControl"),
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        cfn_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::S3BucketPublicAccessBlock,
        tf_type: "aws_s3_bucket_public_access_block",
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::S3BucketPolicy,
        tf_type: "aws_s3_bucket_policy",
        cfn_type: Some("AWS::S3::BucketPolicy"),
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        cfn_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::ApiGatewayAuthorizer,
        tf_type: "aws_apigatewayv2_authorizer",
        tf_aliases: &["aws_api_gateway_authorizer"],
        cfn_type: Some("AWS::ApiGatewayV2::Authorizer"),
        cfn_aliases: &["AWS::ApiGateway::Authorizer"],
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        cfn_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::ApiGatewayStage,
        tf_type: "aws_apigatewayv2_stage",
        tf_aliases: &["aws_api_gateway_stage"],
        cfn_type: Some("AWS::ApiGatewayV2::Stage"),
        cfn_aliases: &["AWS::ApiGateway::Stage"],
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        cfn_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::EksNodeGroup,
        tf_type: "aws_eks_node_group",
        cfn_type: Some("AWS::EKS::Nodegroup"),
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        cfn_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::RouteTable,
        tf_type: "aws_route_table",
        role: ResourceKindClass::CompanionOnly,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::Route,
        tf_type: "aws_route",
        role: ResourceKindClass::CompanionOnly,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::RouteTableAssociation,
        tf_type: "aws_route_table_association",
        role: ResourceKindClass::CompanionOnly,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::SecurityGroupRule,
        tf_type: "aws_security_group_rule",
        tf_aliases: &["aws_vpc_security_group_ingress_rule"],
        cfn_type: Some("AWS::EC2::SecurityGroupIngress"),
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        cfn_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DbSubnetGroup,
        tf_type: "aws_db_subnet_group",
        role: ResourceKindClass::CompanionOnly,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CdkMetadata,
        cfn_type: Some("AWS::CDK::Metadata"),
        role: ResourceKindClass::CompanionOnly,
        cfn_companion_skip: true,
        ..BASE_DESCRIPTOR
    },
    // Terraform utility data sources
    AwsResourceDescriptor {
        key: AwsResourceKey::DataCallerIdentity,
        tf_type: "aws_caller_identity",
        role: ResourceKindClass::UtilityDataSource,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DataRegion,
        tf_type: "aws_region",
        role: ResourceKindClass::UtilityDataSource,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DataAvailabilityZones,
        tf_type: "aws_availability_zones",
        role: ResourceKindClass::UtilityDataSource,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DataPartition,
        tf_type: "aws_partition",
        role: ResourceKindClass::UtilityDataSource,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DataIamPolicyDocument,
        tf_type: "aws_iam_policy_document",
        role: ResourceKindClass::UtilityDataSource,
        is_iam_family: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DataAmi,
        tf_type: "aws_ami",
        role: ResourceKindClass::UtilityDataSource,
        ..BASE_DESCRIPTOR
    },
];

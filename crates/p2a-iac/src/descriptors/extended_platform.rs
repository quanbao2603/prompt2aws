use super::static_props::{meta, props};
use super::{
    AwsResourceDescriptor, AwsResourceKey, CdkConstructSpec, CdkTemplateKind, CfnResourceTemplate,
    HclResourceTemplate, IamDefaultActions, SecurityPattern, SecurityTier, BASE_DESCRIPTOR,
};

pub(super) const EXTENDED_PLATFORM_DESCRIPTORS: &[AwsResourceDescriptor] = &[
    AwsResourceDescriptor {
        key: AwsResourceKey::Route53Zone,
        catalog_slug: "amazon-route-53",
        tf_type: "aws_route53_zone",
        cfn_type: Some("AWS::Route53::HostedZone"),
        slug_patterns: &["route-53", "route_53", "route53"],
        slug_match_order: 250,
        default_resource_props: props(
            HclResourceTemplate::Route53Zone,
            CfnResourceTemplate::DefaultNamed,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::WafV2WebAcl,
        catalog_slug: "aws-waf",
        catalog_meta: meta(
            "aws-waf",
            "service:security-identity:aws-waf",
            "security-identity",
        ),
        tf_type: "aws_wafv2_web_acl",
        cfn_type: Some("AWS::WAFv2::WebACL"),
        slug_patterns: &["waf"],
        slug_match_order: 260,
        tf_resource_importable: true,
        cfn_importable: true,
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_wafv2 as wafv2",
            construct_name: "wafv2.CfnWebACL",
            logical_suffix: "WebAcl",
            arn_attr: None,
            template: CdkTemplateKind::WafV2WebAcl,
        }),
        default_resource_props: props(
            HclResourceTemplate::WafV2WebAcl,
            CfnResourceTemplate::WafV2WebAcl,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CognitoUserPool,
        catalog_slug: "amazon-cognito",
        catalog_meta: meta(
            "amazon-cognito",
            "service:security-identity:amazon-cognito",
            "security-identity",
        ),
        tf_type: "aws_cognito_user_pool",
        cfn_type: Some("AWS::Cognito::UserPool"),
        slug_patterns: &["cognito"],
        slug_match_order: 270,
        tf_resource_importable: true,
        cfn_importable: true,
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_cognito as cognito",
            construct_name: "cognito.CfnUserPool",
            logical_suffix: "UserPool",
            arn_attr: None,
            template: CdkTemplateKind::CognitoUserPool,
        }),
        default_resource_props: props(
            HclResourceTemplate::NamedProjectResource,
            CfnResourceTemplate::DefaultNamed,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::AppSyncGraphqlApi,
        catalog_slug: "aws-appsync",
        tf_type: "aws_appsync_graphql_api",
        cfn_type: Some("AWS::AppSync::GraphQLApi"),
        slug_patterns: &["appsync"],
        slug_match_order: 280,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["appsync:GraphQL"],
            write_actions: &["appsync:GraphQL"],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::AmplifyApp,
        catalog_slug: "aws-amplify",
        tf_type: "aws_amplify_app",
        cfn_type: Some("AWS::Amplify::App"),
        slug_patterns: &["amplify"],
        slug_match_order: 290,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CodeBuildProject,
        catalog_slug: "aws-codebuild",
        tf_type: "aws_codebuild_project",
        cfn_type: Some("AWS::CodeBuild::Project"),
        slug_patterns: &["codebuild"],
        slug_match_order: 300,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: Some("codebuild.amazonaws.com"),
            cfn_cdk_caller: false,
            read_actions: &[],
            write_actions: &[],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CodePipeline,
        catalog_slug: "aws-codepipeline",
        tf_type: "aws_codepipeline",
        slug_patterns: &["codepipeline"],
        slug_match_order: 310,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CodeDeployApp,
        catalog_slug: "aws-codedeploy",
        tf_type: "aws_codedeploy_app",
        slug_patterns: &["codedeploy"],
        slug_match_order: 320,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::OpenSearchDomain,
        catalog_slug: "amazon-opensearch-service",
        tf_type: "aws_opensearch_domain",
        cfn_type: Some("AWS::OpenSearchService::Domain"),
        slug_patterns: &["opensearch", "elasticsearch"],
        slug_match_order: 330,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["es:ESHttpGet", "es:ESHttpPost", "es:ESHttpPut"],
            write_actions: &["es:ESHttpGet", "es:ESHttpPost", "es:ESHttpPut"],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::Database,
            default_port: Some(443),
            cdk_sg_port: None,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::NeptuneCluster,
        catalog_slug: "amazon-neptune",
        tf_type: "aws_neptune_cluster",
        cfn_type: Some("AWS::Neptune::DBCluster"),
        slug_patterns: &["neptune"],
        slug_match_order: 340,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &[
                "neptune-db:ReadDataViaQuery",
                "neptune-db:WriteDataViaQuery",
            ],
            write_actions: &[
                "neptune-db:ReadDataViaQuery",
                "neptune-db:WriteDataViaQuery",
            ],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::Database,
            default_port: Some(8182),
            cdk_sg_port: None,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DocDbCluster,
        catalog_slug: "amazon-documentdb",
        tf_type: "aws_docdb_cluster",
        cfn_type: Some("AWS::DocDB::DBCluster"),
        slug_patterns: &["documentdb", "docdb"],
        slug_match_order: 350,
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::Database,
            default_port: Some(27017),
            cdk_sg_port: None,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::ConfigRecorder,
        catalog_slug: "aws-config",
        tf_type: "aws_config_configuration_recorder",
        cfn_type: Some("AWS::Config::ConfigurationRecorder"),
        slug_exact_aliases: &["config"],
        slug_patterns: &["aws-config", "aws_config"],
        slug_match_order: 360,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CloudTrail,
        catalog_slug: "aws-cloudtrail",
        tf_type: "aws_cloudtrail",
        cfn_type: Some("AWS::CloudTrail::Trail"),
        slug_patterns: &["cloudtrail"],
        slug_match_order: 370,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::MskCluster,
        catalog_slug: "aws-msk",
        tf_type: "aws_msk_cluster",
        cfn_type: Some("AWS::MSK::Cluster"),
        slug_exact_aliases: &["msk"],
        slug_patterns: &["aws-msk", "aws_msk", "managed-streaming"],
        slug_match_order: 380,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::RedshiftCluster,
        catalog_slug: "amazon-redshift",
        tf_type: "aws_redshift_cluster",
        cfn_type: Some("AWS::Redshift::Cluster"),
        slug_patterns: &["redshift"],
        slug_match_order: 390,
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::Database,
            default_port: Some(5439),
            cdk_sg_port: None,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::BatchComputeEnvironment,
        catalog_slug: "aws-batch",
        tf_type: "aws_batch_compute_environment",
        cfn_type: Some("AWS::Batch::ComputeEnvironment"),
        slug_exact_aliases: &["batch"],
        slug_patterns: &["aws-batch", "aws_batch"],
        slug_match_order: 400,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::BackupVault,
        catalog_slug: "aws-backup",
        tf_type: "aws_backup_vault",
        cfn_type: Some("AWS::Backup::BackupVault"),
        slug_exact_aliases: &["backup"],
        slug_patterns: &["aws-backup", "aws_backup"],
        slug_match_order: 410,
        ..BASE_DESCRIPTOR
    },
];

use p2a_schema::model::{ContainerKind, NodeKind};

use super::static_props::{
    meta, props, IAM_ROLE_PROPS, RDS_CLUSTER_PROPS, RDS_INSTANCE_PROPS, S3_PROPS,
};
use super::{
    AwsResourceDescriptor, AwsResourceKey, CdkConstructSpec, CdkTemplateKind, CfnResourceTemplate,
    HclResourceTemplate, IamDefaultActions, ResourceKindClass, SecurityPattern, SecurityTier,
    BASE_DESCRIPTOR,
};

pub(super) const CORE_FOUNDATION_DESCRIPTORS: &[AwsResourceDescriptor] = &[
    AwsResourceDescriptor {
        key: AwsResourceKey::Vpc,
        catalog_slug: "amazon-virtual-private-cloud",
        tf_type: "aws_vpc",
        cfn_type: Some("AWS::EC2::VPC"),
        slug_exact_aliases: &["vpc"],
        slug_patterns: &["virtual-private-cloud", "virtual_private_cloud"],
        slug_match_order: 110,
        role: ResourceKindClass::Container(ContainerKind::Vpc),
        tf_resource_importable: true,
        cfn_importable: true,
        tf_module_hints: &["/vpc/aws", "terraform-aws-vpc"],
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::Subnet,
        tf_type: "aws_subnet",
        cfn_type: Some("AWS::EC2::Subnet"),
        role: ResourceKindClass::Container(ContainerKind::PrivateSubnet),
        tf_resource_importable: true,
        cfn_importable: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::SecurityGroup,
        tf_type: "aws_security_group",
        cfn_type: Some("AWS::EC2::SecurityGroup"),
        role: ResourceKindClass::Container(ContainerKind::SecurityGroup),
        tf_resource_importable: true,
        cfn_importable: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CloudFormationStack,
        cfn_type: Some("AWS::CloudFormation::Stack"),
        role: ResourceKindClass::Container(ContainerKind::ComponentGroup),
        cfn_importable: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::CloudFrontDistribution,
        catalog_slug: "amazon-cloudfront",
        catalog_meta: meta(
            "amazon-cloudfront",
            "service:networking-content-delivery:amazon-cloudfront",
            "networking-content-delivery",
        ),
        tf_type: "aws_cloudfront_distribution",
        cfn_type: Some("AWS::CloudFront::Distribution"),
        slug_patterns: &["cloudfront"],
        slug_match_order: 10,
        tf_resource_importable: true,
        cfn_importable: true,
        tf_module_hints: &["/cloudfront/aws"],
        tf_module_resource_type: Some("module:cloudfront"),
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_cloudfront as cloudfront",
            construct_name: "cloudfront.CfnDistribution",
            logical_suffix: "Distribution",
            arn_attr: None,
            template: CdkTemplateKind::CloudFrontDistribution,
        }),
        default_resource_props: props(
            HclResourceTemplate::CloudFrontDistribution,
            CfnResourceTemplate::CloudFrontDistribution,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::LoadBalancer,
        catalog_slug: "elastic-load-balancing",
        catalog_meta: meta(
            "elastic-load-balancing",
            "service:networking-content-delivery:elastic-load-balancing",
            "networking-content-delivery",
        ),
        tf_type: "aws_lb",
        tf_aliases: &["aws_alb"],
        cfn_type: Some("AWS::ElasticLoadBalancingV2::LoadBalancer"),
        slug_patterns: &[
            "load-balancer",
            "load_balancer",
            "load-balancing",
            "load_balancing",
            "alb",
            "nlb",
            "elb",
        ],
        slug_match_order: 20,
        tf_resource_importable: true,
        cfn_importable: true,
        tf_module_hints: &["/alb/aws", "/elb/aws"],
        tf_module_resource_type: Some("module:alb"),
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_elasticloadbalancingv2 as elbv2",
            construct_name: "elbv2.ApplicationLoadBalancer",
            logical_suffix: "Resource",
            arn_attr: None,
            template: CdkTemplateKind::LoadBalancer,
        }),
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::LoadBalancer,
            default_port: Some(443),
            cdk_sg_port: None,
        }),
        default_resource_props: props(
            HclResourceTemplate::LoadBalancer,
            CfnResourceTemplate::DefaultNamed,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::LbTargetGroup,
        catalog_slug: "elastic-load-balancing",
        catalog_meta: meta(
            "elastic-load-balancing",
            "service:networking-content-delivery:elastic-load-balancing",
            "networking-content-delivery",
        ),
        tf_type: "aws_lb_target_group",
        role: ResourceKindClass::Node(NodeKind::Resource),
        tf_resource_importable: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::ApiGatewayV2Api,
        catalog_slug: "amazon-api-gateway",
        catalog_meta: meta(
            "amazon-api-gateway",
            "service:networking-content-delivery:amazon-api-gateway",
            "networking-content-delivery",
        ),
        tf_type: "aws_apigatewayv2_api",
        tf_aliases: &["aws_api_gateway_rest_api"],
        cfn_type: Some("AWS::ApiGatewayV2::Api"),
        cfn_aliases: &["AWS::ApiGateway::RestApi"],
        slug_exact_aliases: &["apigw"],
        slug_patterns: &["api-gateway", "api_gateway", "apigateway"],
        slug_match_order: 30,
        tf_resource_importable: true,
        cfn_importable: true,
        tf_module_hints: &["/apigateway-v2/aws"],
        tf_module_resource_type: Some("module:apigateway"),
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_apigatewayv2 as apigwv2",
            construct_name: "apigwv2.CfnApi",
            logical_suffix: "HttpApi",
            arn_attr: None,
            template: CdkTemplateKind::ApiGatewayV2,
        }),
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::LoadBalancer,
            default_port: Some(443),
            cdk_sg_port: None,
        }),
        default_resource_props: props(
            HclResourceTemplate::ApiGatewayV2,
            CfnResourceTemplate::ApiGatewayV2,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::RdsCluster,
        catalog_slug: "amazon-rds",
        catalog_meta: meta("amazon-rds", "service:databases:amazon-rds", "databases"),
        tf_type: "aws_rds_cluster",
        cfn_type: Some("AWS::RDS::DBCluster"),
        slug_patterns: &["aurora"],
        slug_match_order: 40,
        role: ResourceKindClass::Node(NodeKind::Database),
        tf_resource_importable: true,
        cfn_importable: true,
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_rds as rds",
            construct_name: "rds.DatabaseInstance",
            logical_suffix: "Resource",
            arn_attr: None,
            template: CdkTemplateKind::RdsDatabase,
        }),
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::Database,
            default_port: Some(5432),
            cdk_sg_port: Some(5432),
        }),
        default_resource_props: props(
            HclResourceTemplate::PlaceholderComment,
            CfnResourceTemplate::StaticProps(RDS_CLUSTER_PROPS),
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::DbInstance,
        catalog_slug: "amazon-rds",
        catalog_meta: meta("amazon-rds", "service:databases:amazon-rds", "databases"),
        tf_type: "aws_db_instance",
        cfn_type: Some("AWS::RDS::DBInstance"),
        slug_patterns: &["rds", "relational-database"],
        slug_match_order: 50,
        role: ResourceKindClass::Node(NodeKind::Database),
        tf_resource_importable: true,
        cfn_importable: true,
        tf_module_hints: &["/rds/aws", "/rds-aurora/aws"],
        tf_module_resource_type: Some("module:rds"),
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_rds as rds",
            construct_name: "rds.DatabaseInstance",
            logical_suffix: "Resource",
            arn_attr: None,
            template: CdkTemplateKind::RdsDatabase,
        }),
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::Database,
            default_port: Some(5432),
            cdk_sg_port: Some(5432),
        }),
        default_resource_props: props(
            HclResourceTemplate::RdsDbInstance,
            CfnResourceTemplate::StaticProps(RDS_INSTANCE_PROPS),
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::ElastiCacheReplicationGroup,
        catalog_slug: "amazon-elasticache",
        catalog_meta: meta(
            "amazon-elasticache",
            "service:databases:amazon-elasticache",
            "databases",
        ),
        tf_type: "aws_elasticache_replication_group",
        cfn_type: Some("AWS::ElastiCache::ReplicationGroup"),
        slug_patterns: &["elasticache", "redis", "memcached"],
        slug_match_order: 60,
        role: ResourceKindClass::Node(NodeKind::Database),
        tf_resource_importable: true,
        cfn_importable: true,
        tf_module_hints: &["/elasticache/aws"],
        tf_module_resource_type: Some("module:elasticache"),
        security_pattern: Some(SecurityPattern {
            tier: SecurityTier::Cache,
            default_port: Some(6379),
            cdk_sg_port: Some(6379),
        }),
        default_resource_props: props(
            HclResourceTemplate::ElastiCacheReplicationGroup,
            CfnResourceTemplate::DefaultNamed,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::InternetGateway,
        catalog_slug: "amazon-vpc-internet-gateway",
        tf_type: "aws_internet_gateway",
        cfn_type: Some("AWS::EC2::InternetGateway"),
        slug_exact_aliases: &["igw"],
        slug_patterns: &["internet-gateway", "internet_gateway"],
        slug_match_order: 70,
        default_resource_props: props(
            HclResourceTemplate::InternetGateway,
            CfnResourceTemplate::DefaultNamed,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::NatGateway,
        catalog_slug: "amazon-vpc-nat-gateway",
        tf_type: "aws_nat_gateway",
        cfn_type: Some("AWS::EC2::NatGateway"),
        slug_exact_aliases: &["nat"],
        slug_patterns: &["nat-gateway", "nat_gateway"],
        slug_match_order: 80,
        default_resource_props: props(
            HclResourceTemplate::NatGateway,
            CfnResourceTemplate::DefaultNamed,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::VpcEndpoint,
        catalog_slug: "amazon-vpc-endpoints",
        tf_type: "aws_vpc_endpoint",
        cfn_type: Some("AWS::EC2::VPCEndpoint"),
        slug_exact_aliases: &["vpce"],
        slug_patterns: &["vpc-endpoint", "vpc_endpoint", "vpc-endpoints"],
        slug_match_order: 90,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::TransitGateway,
        catalog_slug: "aws-transit-gateway",
        tf_type: "aws_ec2_transit_gateway",
        slug_exact_aliases: &["tgw"],
        slug_patterns: &["transit-gateway", "transit_gateway"],
        slug_match_order: 100,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::IamRole,
        catalog_slug: "aws-identity-and-access-management",
        catalog_meta: meta(
            "aws-identity-and-access-management",
            "service:security-identity:aws-identity-and-access-management",
            "security-identity",
        ),
        tf_type: "aws_iam_role",
        cfn_type: Some("AWS::IAM::Role"),
        slug_patterns: &["identity-and-access-management", "iam"],
        slug_match_order: 120,
        tf_resource_importable: true,
        cfn_importable: true,
        is_iam_family: true,
        default_resource_props: props(
            HclResourceTemplate::IamRole,
            CfnResourceTemplate::StaticProps(IAM_ROLE_PROPS),
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::IamPolicy,
        catalog_slug: "aws-identity-and-access-management",
        catalog_meta: meta(
            "aws-identity-and-access-management",
            "service:security-identity:aws-identity-and-access-management",
            "security-identity",
        ),
        tf_type: "aws_iam_policy",
        cfn_type: Some("AWS::IAM::Policy"),
        tf_resource_importable: true,
        cfn_importable: true,
        is_iam_family: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::S3Bucket,
        catalog_slug: "amazon-simple-storage-service",
        catalog_meta: meta(
            "amazon-simple-storage-service",
            "service:storage:amazon-simple-storage-service",
            "storage",
        ),
        tf_type: "aws_s3_bucket",
        cfn_type: Some("AWS::S3::Bucket"),
        slug_exact_aliases: &["s3", "amazon-s3", "amazon_s3"],
        slug_patterns: &["simple-storage-service", "simple_storage_service"],
        slug_match_order: 130,
        tf_resource_importable: true,
        cfn_importable: true,
        tf_module_hints: &["/s3-bucket/aws"],
        tf_module_resource_type: Some("module:s3"),
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_s3 as s3",
            construct_name: "s3.Bucket",
            logical_suffix: "Resource",
            arn_attr: Some("bucketArn"),
            template: CdkTemplateKind::S3Bucket,
        }),
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["s3:GetObject", "s3:ListBucket"],
            write_actions: &["s3:GetObject", "s3:PutObject", "s3:ListBucket"],
            starter_actions: &["s3:GetObject", "s3:PutObject", "s3:ListBucket"],
            cfn_starter_enabled: true,
        }),
        default_resource_props: props(
            HclResourceTemplate::S3Bucket,
            CfnResourceTemplate::StaticProps(S3_PROPS),
        ),
        ..BASE_DESCRIPTOR
    },
];

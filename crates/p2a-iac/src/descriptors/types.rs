//! Pure descriptor data types (`AwsResourceKey`, `AwsResourceDescriptor`, templates, and base defaults).

use p2a_schema::model::{ContainerKind, NodeKind};
/// Stable key identifying every canonical AWS resource, container, companion, or utility entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AwsResourceKey {
    // Containers
    Vpc,
    Subnet,
    SecurityGroup,
    CloudFormationStack,

    // Core services & edge/GenAI/serverless workloads
    CloudFrontDistribution,
    LoadBalancer,
    LbTargetGroup,
    ApiGatewayV2Api,
    RdsCluster,
    DbInstance,
    ElastiCacheReplicationGroup,
    InternetGateway,
    NatGateway,
    VpcEndpoint,
    TransitGateway,
    IamRole,
    IamPolicy,
    S3Bucket,
    DynamoDbTable,
    SqsQueue,
    SnsTopic,
    LambdaPermission,
    LambdaFunction,
    EcsService,
    EcsTaskDefinition,
    EcsCluster,
    EksCluster,
    EcrRepository,
    Ec2Instance,
    Route53Zone,
    WafV2WebAcl,
    CognitoUserPool,
    EventRule,
    EventBus,
    MetricAlarm,
    LogGroup,
    SsmParameter,
    BedrockInferenceProfile,
    BedrockCustomModel,
    BedrockGuardrail,
    BedrockLoggingConfig,

    // Extended AWS services
    AppSyncGraphqlApi,
    AmplifyApp,
    CodeBuildProject,
    CodePipeline,
    CodeDeployApp,
    OpenSearchDomain,
    NeptuneCluster,
    DocDbCluster,
    ConfigRecorder,
    CloudTrail,
    MskCluster,
    RedshiftCluster,
    BatchComputeEnvironment,
    BackupVault,
    StepFunctionsStateMachine,
    KmsKey,
    SecretsManagerSecret,
    FirehoseDeliveryStream,
    KinesisStream,
    EfsFileSystem,
    EbsVolume,
    FsxLustreFileSystem,
    AthenaWorkgroup,
    GlueCatalogDatabase,
    CurReportDefinition,
    SesDomainIdentity,
    AcmCertificate,
    ShieldProtection,
    GuardDutyDetector,
    Inspector2Enabler,
    XraySamplingRule,
    AutoScalingGroup,
    ElasticBeanstalkApp,
    DirectConnectConnection,
    EmrCluster,
    SageMakerNotebook,
    IotThing,
    MqBroker,
    BudgetsBudget,
    SecurityHubAccount,

    // Companion & wiring resources
    EventTarget,
    IamRolePolicy,
    IamRolePolicyAttachment,
    CloudFrontOac,
    S3BucketPublicAccessBlock,
    S3BucketPolicy,
    ApiGatewayAuthorizer,
    ApiGatewayStage,
    EksNodeGroup,
    RouteTable,
    Route,
    RouteTableAssociation,
    SecurityGroupRule,
    DbSubnetGroup,
    CdkMetadata,

    // Terraform utility data sources
    DataCallerIdentity,
    DataRegion,
    DataAvailabilityZones,
    DataPartition,
    DataIamPolicyDocument,
    DataAmi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceKindClass {
    Container(ContainerKind),
    Node(NodeKind),
    CompanionOnly,
    UtilityDataSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogMappingMeta {
    pub slug: &'static str,
    pub entry_id: &'static str,
    pub category: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdkTemplateKind {
    None,
    S3Bucket,
    DynamoDbTable,
    LambdaFunction,
    EcsCluster,
    RdsDatabase,
    LoadBalancer,
    SqsQueue,
    SnsTopic,
    LogGroup,
    CloudFrontDistribution,
    ApiGatewayV2,
    WafV2WebAcl,
    CognitoUserPool,
    ContainerWorkload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CdkConstructSpec {
    pub import_clause: &'static str,
    pub construct_name: &'static str,
    pub logical_suffix: &'static str,
    pub arn_attr: Option<&'static str>,
    pub template: CdkTemplateKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IamDefaultActions {
    pub compute_principal: Option<&'static str>,
    pub cfn_cdk_caller: bool,
    pub read_actions: &'static [&'static str],
    pub write_actions: &'static [&'static str],
    pub starter_actions: &'static [&'static str],
    pub cfn_starter_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityTier {
    LoadBalancer,
    Compute,
    Database,
    Cache,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecurityPattern {
    pub tier: SecurityTier,
    pub default_port: Option<u16>,
    pub cdk_sg_port: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HclResourceTemplate {
    PlaceholderComment,
    NamedProjectResource,
    S3Bucket,
    EcsOrEksContainer,
    LambdaFunction,
    Ec2Instance,
    LoadBalancer,
    CloudFrontDistribution,
    ApiGatewayV2,
    InternetGateway,
    NatGateway,
    Route53Zone,
    DynamoDbTable,
    RdsDbInstance,
    ElastiCacheReplicationGroup,
    IamRole,
    WafV2WebAcl,
    EventRule,
    MetricAlarm,
    LogGroup,
    SsmParameter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CfnStaticProp {
    Bool(bool),
    Int(i64),
    Str(&'static str),
    Json(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CfnResourceTemplate {
    DefaultNamed,
    StaticProps(&'static [(&'static str, CfnStaticProp)]),
    CloudFrontDistribution,
    ApiGatewayV2,
    WafV2WebAcl,
    ContainerWorkload,
    EventRule,
    MetricAlarm,
    LogGroup,
    SsmParameter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultResourceProps {
    pub hcl: HclResourceTemplate,
    pub cfn: CfnResourceTemplate,
    pub cfn_metadata_map: &'static [(&'static str, &'static str)],
}

/// Canonical bidirectional AWS resource descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwsResourceDescriptor {
    pub key: AwsResourceKey,
    pub catalog_slug: &'static str,
    pub catalog_meta: Option<CatalogMappingMeta>,
    pub tf_type: &'static str,
    pub tf_aliases: &'static [&'static str],
    pub cfn_type: Option<&'static str>,
    pub cfn_aliases: &'static [&'static str],
    pub slug_exact_aliases: &'static [&'static str],
    pub slug_patterns: &'static [&'static str],
    pub slug_match_order: u16,
    pub role: ResourceKindClass,
    pub tf_resource_importable: bool,
    pub tf_data_importable: bool,
    pub tf_companion_skip: bool,
    pub cfn_importable: bool,
    pub cfn_meta_to_tf_enabled: bool,
    pub cfn_companion_skip: bool,
    pub is_bedrock_target: bool,
    pub is_bedrock_companion: bool,
    pub is_bedrock_family: bool,
    pub is_iam_family: bool,
    pub tf_module_hints: &'static [&'static str],
    pub tf_module_resource_type: Option<&'static str>,
    pub cdk_construct: Option<CdkConstructSpec>,
    pub iam_default_actions: Option<IamDefaultActions>,
    pub security_pattern: Option<SecurityPattern>,
    pub default_resource_props: DefaultResourceProps,
}

pub(crate) const BASE_DESCRIPTOR: AwsResourceDescriptor = AwsResourceDescriptor {
    key: AwsResourceKey::Vpc,
    catalog_slug: "",
    catalog_meta: None,
    tf_type: "",
    tf_aliases: &[],
    cfn_type: None,
    cfn_aliases: &[],
    slug_exact_aliases: &[],
    slug_patterns: &[],
    slug_match_order: u16::MAX,
    role: ResourceKindClass::Node(NodeKind::Service),
    tf_resource_importable: false,
    tf_data_importable: false,
    tf_companion_skip: false,
    cfn_importable: false,
    cfn_meta_to_tf_enabled: false,
    cfn_companion_skip: false,
    is_bedrock_target: false,
    is_bedrock_companion: false,
    is_bedrock_family: false,
    is_iam_family: false,
    tf_module_hints: &[],
    tf_module_resource_type: None,
    cdk_construct: None,
    iam_default_actions: None,
    security_pattern: None,
    default_resource_props: DefaultResourceProps {
        hcl: HclResourceTemplate::PlaceholderComment,
        cfn: CfnResourceTemplate::DefaultNamed,
        cfn_metadata_map: &[],
    },
};

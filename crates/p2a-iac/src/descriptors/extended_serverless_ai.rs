use p2a_schema::model::NodeKind;

use super::static_props::{meta, props};
use super::{
    AwsResourceDescriptor, AwsResourceKey, CdkConstructSpec, CdkTemplateKind, CfnResourceTemplate,
    DefaultResourceProps, HclResourceTemplate, IamDefaultActions, ResourceKindClass,
    BASE_DESCRIPTOR,
};

const EVENT_RULE_META: &[(&str, &str)] = &[
    ("Name", "name"),
    ("Description", "description"),
    ("EventBusName", "event_bus_name"),
    ("EventPattern", "event_pattern"),
    ("ScheduleExpression", "schedule_expression"),
    ("State", "state"),
    ("Targets", "targets"),
];

const ALARM_META: &[(&str, &str)] = &[
    ("AlarmName", "alarm_name"),
    ("MetricName", "metric_name"),
    ("Namespace", "namespace"),
    ("Statistic", "statistic"),
    ("Period", "period"),
    ("EvaluationPeriods", "evaluation_periods"),
    ("Threshold", "threshold"),
    ("ComparisonOperator", "comparison_operator"),
    ("TreatMissingData", "treat_missing_data"),
    ("AlarmDescription", "alarm_description"),
    ("Dimensions", "dimensions"),
];

const LOG_GROUP_META: &[(&str, &str)] = &[
    ("LogGroupName", "log_group_name"),
    ("RetentionInDays", "retention_in_days"),
    ("KmsKeyId", "kms_key_id"),
];

const SSM_PARAM_META: &[(&str, &str)] = &[
    ("Name", "name"),
    ("Type", "parameter_type"),
    ("KeyId", "kms_key_id"),
    ("Description", "description"),
    ("Tier", "tier"),
    ("DataType", "data_type"),
];

pub(super) const EXTENDED_SERVERLESS_AI_DESCRIPTORS: &[AwsResourceDescriptor] = &[
    AwsResourceDescriptor {
        key: AwsResourceKey::SsmParameter,
        catalog_slug: "aws-systems-manager",
        catalog_meta: meta(
            "aws-systems-manager",
            "service:management-tools:aws-systems-manager",
            "management-tools",
        ),
        tf_type: "aws_ssm_parameter",
        cfn_type: Some("AWS::SSM::Parameter"),
        slug_exact_aliases: &["ssm"],
        slug_patterns: &[
            "aws-ssm",
            "aws_ssm",
            "systems-manager",
            "systems_manager",
            "parameter-store",
            "parameter_store",
        ],
        slug_match_order: 420,
        tf_resource_importable: true,
        cfn_importable: true,
        cfn_meta_to_tf_enabled: true,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["ssm:GetParameter", "ssm:GetParameters"],
            write_actions: &["ssm:GetParameter", "ssm:GetParameters"],
            starter_actions: &["ssm:GetParameter", "ssm:GetParameters"],
            cfn_starter_enabled: true,
        }),
        default_resource_props: DefaultResourceProps {
            hcl: HclResourceTemplate::SsmParameter,
            cfn: CfnResourceTemplate::SsmParameter,
            cfn_metadata_map: SSM_PARAM_META,
        },
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::EventRule,
        catalog_slug: "amazon-eventbridge",
        catalog_meta: meta(
            "amazon-eventbridge",
            "service:application-integration:amazon-eventbridge",
            "application-integration",
        ),
        tf_type: "aws_cloudwatch_event_rule",
        cfn_type: Some("AWS::Events::Rule"),
        slug_patterns: &[
            "eventbridge-rule",
            "eventbridge_rule",
            "event-rule",
            "event_rule",
        ],
        slug_match_order: 430,
        tf_resource_importable: true,
        cfn_importable: true,
        cfn_meta_to_tf_enabled: true,
        default_resource_props: DefaultResourceProps {
            hcl: HclResourceTemplate::EventRule,
            cfn: CfnResourceTemplate::EventRule,
            cfn_metadata_map: EVENT_RULE_META,
        },
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::EventBus,
        catalog_slug: "amazon-eventbridge",
        catalog_meta: meta(
            "amazon-eventbridge",
            "service:application-integration:amazon-eventbridge",
            "application-integration",
        ),
        tf_type: "aws_cloudwatch_event_bus",
        cfn_type: Some("AWS::Events::EventBus"),
        slug_patterns: &["eventbridge"],
        slug_match_order: 440,
        tf_resource_importable: true,
        cfn_importable: true,
        cfn_meta_to_tf_enabled: true,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["events:PutEvents"],
            write_actions: &["events:PutEvents"],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        default_resource_props: props(
            HclResourceTemplate::NamedProjectResource,
            CfnResourceTemplate::DefaultNamed,
        ),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::StepFunctionsStateMachine,
        catalog_slug: "aws-step-functions",
        tf_type: "aws_sfn_state_machine",
        cfn_type: Some("AWS::StepFunctions::StateMachine"),
        slug_exact_aliases: &["sfn"],
        slug_patterns: &["step-functions", "step_functions"],
        slug_match_order: 450,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["states:StartExecution", "states:DescribeExecution"],
            write_actions: &["states:StartExecution", "states:DescribeExecution"],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::MetricAlarm,
        catalog_slug: "amazon-cloudwatch",
        catalog_meta: meta(
            "amazon-cloudwatch",
            "service:management-tools:amazon-cloudwatch",
            "management-tools",
        ),
        tf_type: "aws_cloudwatch_metric_alarm",
        cfn_type: Some("AWS::CloudWatch::Alarm"),
        slug_patterns: &[
            "cloudwatch-alarm",
            "cloudwatch_alarm",
            "metric-alarm",
            "metric_alarm",
            "cloudwatch-metric-alarm",
        ],
        slug_match_order: 460,
        tf_resource_importable: true,
        cfn_importable: true,
        cfn_meta_to_tf_enabled: true,
        default_resource_props: DefaultResourceProps {
            hcl: HclResourceTemplate::MetricAlarm,
            cfn: CfnResourceTemplate::MetricAlarm,
            cfn_metadata_map: ALARM_META,
        },
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::LogGroup,
        catalog_slug: "amazon-cloudwatch",
        catalog_meta: meta(
            "amazon-cloudwatch",
            "service:management-tools:amazon-cloudwatch",
            "management-tools",
        ),
        tf_type: "aws_cloudwatch_log_group",
        cfn_type: Some("AWS::Logs::LogGroup"),
        slug_patterns: &["cloudwatch"],
        slug_match_order: 470,
        tf_resource_importable: true,
        cfn_importable: true,
        cfn_meta_to_tf_enabled: true,
        cdk_construct: Some(CdkConstructSpec {
            import_clause: "aws_logs as logs",
            construct_name: "logs.LogGroup",
            logical_suffix: "Resource",
            arn_attr: None,
            template: CdkTemplateKind::LogGroup,
        }),
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["logs:CreateLogStream", "logs:PutLogEvents"],
            write_actions: &["logs:CreateLogStream", "logs:PutLogEvents"],
            starter_actions: &["logs:CreateLogStream", "logs:PutLogEvents"],
            cfn_starter_enabled: true,
        }),
        default_resource_props: DefaultResourceProps {
            hcl: HclResourceTemplate::LogGroup,
            cfn: CfnResourceTemplate::LogGroup,
            cfn_metadata_map: LOG_GROUP_META,
        },
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::KmsKey,
        catalog_slug: "aws-key-management-service",
        catalog_meta: meta(
            "aws-key-management-service",
            "service:security-identity:aws-key-management-service",
            "security-identity",
        ),
        tf_type: "aws_kms_key",
        cfn_type: Some("AWS::KMS::Key"),
        slug_patterns: &["kms", "key-management"],
        slug_match_order: 480,
        tf_resource_importable: true,
        tf_data_importable: true,
        cfn_importable: true,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &["kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey"],
            write_actions: &["kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey"],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::SecretsManagerSecret,
        catalog_slug: "aws-secrets-manager",
        catalog_meta: meta(
            "aws-secrets-manager",
            "service:security-identity:aws-secrets-manager",
            "security-identity",
        ),
        tf_type: "aws_secretsmanager_secret",
        cfn_type: Some("AWS::SecretsManager::Secret"),
        slug_patterns: &["secrets-manager", "secrets_manager", "secretsmanager"],
        slug_match_order: 490,
        tf_data_importable: true,
        iam_default_actions: Some(IamDefaultActions {
            compute_principal: None,
            cfn_cdk_caller: false,
            read_actions: &[
                "secretsmanager:GetSecretValue",
                "secretsmanager:DescribeSecret",
            ],
            write_actions: &[
                "secretsmanager:GetSecretValue",
                "secretsmanager:DescribeSecret",
            ],
            starter_actions: &[],
            cfn_starter_enabled: false,
        }),
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::BedrockInferenceProfile,
        catalog_slug: "amazon-bedrock",
        catalog_meta: meta(
            "amazon-bedrock",
            "service:artificial-intelligence:amazon-bedrock",
            "artificial-intelligence",
        ),
        tf_type: "aws_bedrock_inference_profile",
        slug_patterns: &["bedrock-inference-profile", "bedrock_inference_profile"],
        slug_match_order: 690,
        tf_resource_importable: true,
        is_bedrock_target: true,
        is_bedrock_family: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::BedrockCustomModel,
        catalog_slug: "amazon-bedrock",
        catalog_meta: meta(
            "amazon-bedrock",
            "service:artificial-intelligence:amazon-bedrock",
            "artificial-intelligence",
        ),
        tf_type: "aws_bedrock_custom_model",
        slug_patterns: &["bedrock"],
        slug_match_order: 700,
        tf_resource_importable: true,
        is_bedrock_target: true,
        is_bedrock_family: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::BedrockGuardrail,
        catalog_slug: "amazon-bedrock",
        catalog_meta: meta(
            "amazon-bedrock",
            "service:artificial-intelligence:amazon-bedrock",
            "artificial-intelligence",
        ),
        tf_type: "aws_bedrock_guardrail",
        cfn_type: Some("AWS::Bedrock::Guardrail"),
        role: ResourceKindClass::Node(NodeKind::Service),
        tf_resource_importable: true,
        tf_companion_skip: true,
        cfn_importable: true,
        is_bedrock_companion: true,
        is_bedrock_family: true,
        ..BASE_DESCRIPTOR
    },
    AwsResourceDescriptor {
        key: AwsResourceKey::BedrockLoggingConfig,
        catalog_slug: "amazon-bedrock",
        catalog_meta: meta(
            "amazon-bedrock",
            "service:artificial-intelligence:amazon-bedrock",
            "artificial-intelligence",
        ),
        tf_type: "aws_bedrock_model_invocation_logging_configuration",
        role: ResourceKindClass::CompanionOnly,
        tf_companion_skip: true,
        is_bedrock_companion: true,
        is_bedrock_family: true,
        ..BASE_DESCRIPTOR
    },
];

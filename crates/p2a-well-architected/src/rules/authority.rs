//! Declarative verified AWS Well-Architected, Security Hub FSBP, and AWS Config authority catalog.
//!
//! Every built-in rule registered in [`crate::rules::RuleRegistry::default_aws_rules`] maps 1-to-1
//! to a verified official AWS Well-Architected Best Practice ID, canonical `docs.aws.amazon.com`
//! documentation URL, accurate [`EvaluationScope`], and (only where an exact official AWS control
//! exists) Security Hub FSBP control ID and AWS Config Managed Rule identifier.

use crate::model::{is_safe_aws_doc_url, AwsAuthorityRef, EvaluationScope};

/// Static authority descriptor entry for a built-in AWS Well-Architected or Guardrail rule.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BuiltinRuleAuthorityEntry {
    pub rule_id: &'static str,
    pub wa_best_practice_id: &'static str,
    pub security_hub_control_id: Option<&'static str>,
    pub aws_config_rule_id: Option<&'static str>,
    pub aws_doc_url: &'static str,
    pub evaluation_scope: EvaluationScope,
}

impl BuiltinRuleAuthorityEntry {
    fn to_authority_ref(self) -> AwsAuthorityRef {
        AwsAuthorityRef {
            wa_best_practice_id: self.wa_best_practice_id.to_string(),
            security_hub_control_id: self.security_hub_control_id.map(str::to_string),
            aws_config_rule_id: self.aws_config_rule_id.map(str::to_string),
            aws_doc_url: self.aws_doc_url.to_string(),
            evaluation_scope: self.evaluation_scope,
        }
    }
}

const fn auth(
    rule_id: &'static str,
    wa_best_practice_id: &'static str,
    security_hub_control_id: Option<&'static str>,
    aws_config_rule_id: Option<&'static str>,
    aws_doc_url: &'static str,
    evaluation_scope: EvaluationScope,
) -> BuiltinRuleAuthorityEntry {
    BuiltinRuleAuthorityEntry {
        rule_id,
        wa_best_practice_id,
        security_hub_control_id,
        aws_config_rule_id,
        aws_doc_url,
        evaluation_scope,
    }
}

const TOPO: EvaluationScope = EvaluationScope::TopologyVerifiable;
const CONFIG: EvaluationScope = EvaluationScope::ConfigMetadataRequired;

/// Exhaustive 1-to-1 AWS authority catalog for all 38 built-in rules.
pub(crate) const BUILTIN_RULE_AUTHORITIES: &[BuiltinRuleAuthorityEntry] = &[
    // --- Security Pillar (15 rules) ---
    auth(
        "SEC-S3-PUBLIC-001",
        "SEC08-BP04",
        Some("S3.8"),
        Some("s3-bucket-level-public-access-prohibited"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html",
        CONFIG,
    ),
    auth(
        "SEC-IAM-WILDCARD-001",
        "SEC03-BP01",
        Some("IAM.1"),
        Some("iam-policy-no-statements-with-admin-access"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/permissions-management.html",
        CONFIG,
    ),
    auth(
        "SEC-SG-PUBLIC-INGRESS-001",
        "SEC05-BP02",
        Some("EC2.19"),
        Some("restricted-ssh"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-networks.html",
        CONFIG,
    ),
    auth(
        "SEC-ENCRYPTION-MISSING-001",
        "SEC08-BP02",
        Some("RDS.3"),
        Some("rds-storage-encrypted"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html",
        CONFIG,
    ),
    auth(
        "SEC-SECRETS-EXPOSURE-001",
        "SEC02-BP03",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/identity-management.html",
        CONFIG,
    ),
    auth(
        "SEC-TLS-MISSING-001",
        "SEC09-BP02",
        Some("CloudFront.3"),
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-in-transit.html",
        CONFIG,
    ),
    auth(
        "SEC-PUBLIC-DATABASE-001",
        "SEC05-BP01",
        Some("RDS.2"),
        Some("rds-instance-public-access-check"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-networks.html",
        CONFIG,
    ),
    auth(
        "SEC-SSM-SECURESTRING-KMS-001",
        "SEC08-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html",
        CONFIG,
    ),
    auth(
        "SEC-SSM-RUNTIME-DECRYPT-001",
        "SEC02-BP03",
        None,
        None,
        "https://docs.aws.amazon.com/systems-manager/latest/userguide/sysman-paramstore-securestring.html",
        CONFIG,
    ),
    auth(
        "SEC-BEDROCK-GUARDRAILS-001",
        "GENSEC02-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/generative-ai-lens/security-pillar.html",
        CONFIG,
    ),
    auth(
        "SEC-APIGW-AUTH-001",
        "SEC03-BP01",
        Some("APIGateway.8"),
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/permissions-management.html",
        CONFIG,
    ),
    auth(
        "SEC-CLOUDFRONT-OAC-001",
        "SEC08-BP04",
        Some("CloudFront.13"),
        None,
        "https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-restricting-access-to-s3.html",
        CONFIG,
    ),
    auth(
        "SEC-CLOUDFRONT-WAF-001",
        "SEC05-BP03",
        Some("CloudFront.6"),
        Some("cloudfront-associated-with-waf"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-networks.html",
        CONFIG,
    ),
    auth(
        "SEC-EDGE-WAF-001",
        "SEC05-BP03",
        Some("APIGateway.4"),
        Some("alb-waf-enabled"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-networks.html",
        CONFIG,
    ),
    auth(
        "SEC-KMS-ROTATION-001",
        "SEC08-BP01",
        Some("KMS.4"),
        Some("cmk-backing-key-rotation-enabled"),
        "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/protecting-data-at-rest.html",
        CONFIG,
    ),
    // --- Reliability Pillar (10 rules) ---
    auth(
        "REL-MULTI-AZ-MISSING-001",
        "REL10-BP01",
        Some("RDS.5"),
        Some("rds-multi-az-support"),
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/use-fault-isolation-to-protect-your-workload.html",
        CONFIG,
    ),
    auth(
        "REL-BACKUP-MISSING-001",
        "REL09-BP01",
        Some("RDS.11"),
        Some("db-instance-backup-enabled"),
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/backing-up-data.html",
        CONFIG,
    ),
    auth(
        "REL-DYNAMODB-PITR-001",
        "REL09-BP01",
        Some("DynamoDB.2"),
        Some("dynamodb-pitr-enabled"),
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/backing-up-data.html",
        CONFIG,
    ),
    auth(
        "REL-NAT-SINGLE-AZ-001",
        "REL10-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/use-fault-isolation-to-protect-your-workload.html",
        TOPO,
    ),
    auth(
        "REL-SINGLE-INSTANCE-001",
        "REL10-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/use-fault-isolation-to-protect-your-workload.html",
        CONFIG,
    ),
    auth(
        "REL-LAMBDA-FAILURE-001",
        "REL04-BP02",
        None,
        Some("lambda-dlq-check"),
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/design-interactions-in-a-distributed-system-to-prevent-failures.html",
        CONFIG,
    ),
    auth(
        "REL-EVENTBRIDGE-DELIVERY-001",
        "REL04-BP02",
        None,
        None,
        "https://docs.aws.amazon.com/eventbridge/latest/userguide/eb-rule-dlq.html",
        CONFIG,
    ),
    auth(
        "REL-APIGW-THROTTLING-001",
        "REL05-BP02",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/design-interactions-in-a-distributed-system-to-mitigate-or-withstand-failures.html",
        CONFIG,
    ),
    auth(
        "REL-ECS-MULTIAZ-001",
        "REL10-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/use-fault-isolation-to-protect-your-workload.html",
        CONFIG,
    ),
    auth(
        "REL-EKS-MULTIAZ-001",
        "REL10-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/use-fault-isolation-to-protect-your-workload.html",
        CONFIG,
    ),
    // --- Cost Optimization Pillar (5 rules) ---
    auth(
        "COST-NAT-GATEWAY-COUNT-001",
        "COST08-BP02",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/cost-optimization-pillar/plan-for-data-transfer-charges.html",
        TOPO,
    ),
    auth(
        "COST-IDLE-RESOURCE-001",
        "COST03-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/cost-optimization-pillar/monitor-cost-and-usage.html",
        TOPO,
    ),
    auth(
        "COST-BUDGET-EXCEEDED-001",
        "COST02-BP05",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/cost-optimization-pillar/governance.html",
        CONFIG,
    ),
    auth(
        "COST-UNKNOWN-PRICING-001",
        "COST06-BP02",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/cost-optimization-pillar/cost-effective-resources.html",
        CONFIG,
    ),
    auth(
        "COST-BEDROCK-TOKEN-BUDGET-001",
        "GENCOST02-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/generative-ai-lens/cost-optimization-pillar.html",
        CONFIG,
    ),
    // --- Operational Excellence Pillar (3 rules) ---
    auth(
        "OPS-AUDIT-LOGGING-MISSING-001",
        "OPS08-BP02",
        Some("CloudTrail.1"),
        Some("cloudtrail-enabled"),
        "https://docs.aws.amazon.com/wellarchitected/latest/operational-excellence-pillar/ops_workload_observability_analyze_logs.html",
        TOPO,
    ),
    auth(
        "OPS-LOG-RETENTION-001",
        "OPS08-BP02",
        Some("CloudWatch.16"),
        Some("cw-loggroup-retention-period-check"),
        "https://docs.aws.amazon.com/AmazonCloudWatch/latest/logs/Working-with-log-groups-and-streams.html",
        CONFIG,
    ),
    auth(
        "OPS-BEDROCK-LOGGING-001",
        "OPS08-BP02",
        None,
        None,
        "https://docs.aws.amazon.com/bedrock/latest/userguide/model-invocation-logging.html",
        CONFIG,
    ),
    // --- Performance Efficiency Pillar (2 rules) ---
    auth(
        "PERF-BOTTLENECK-001",
        "PERF03-BP01",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/performance-efficiency-pillar/selection.html",
        TOPO,
    ),
    auth(
        "PERF-VPC-ENDPOINT-001",
        "PERF04-BP02",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/performance-efficiency-pillar/networking.html",
        TOPO,
    ),
    // --- Sustainability Pillar (3 rules) ---
    auth(
        "SUS-GRAVITON-RIGHTSIZE-001",
        "SUS05-BP02",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/sustainability-pillar/hardware-and-services.html",
        CONFIG,
    ),
    auth(
        "SUS-S3-LIFECYCLE-001",
        "SUS04-BP03",
        None,
        Some("s3-lifecycle-policy-check"),
        "https://docs.aws.amazon.com/wellarchitected/latest/sustainability-pillar/data-management-patterns.html",
        CONFIG,
    ),
    auth(
        "SUS-DATA-TRANSFER-001",
        "SUS02-BP04",
        None,
        None,
        "https://docs.aws.amazon.com/wellarchitected/latest/sustainability-pillar/user-behavior-patterns.html",
        TOPO,
    ),
];

/// Returns verified AWS authority metadata for a built-in rule only when its descriptor is valid.
pub(crate) fn builtin_rule_authority(rule_id: &str) -> Option<AwsAuthorityRef> {
    let entry = BUILTIN_RULE_AUTHORITIES
        .iter()
        .find(|entry| entry.rule_id == rule_id)?;
    let authority = entry.to_authority_ref();
    is_safe_aws_doc_url(&authority.aws_doc_url).then_some(authority)
}

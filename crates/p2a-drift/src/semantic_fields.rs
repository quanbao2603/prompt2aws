//! Single source of truth for cross-source semantic metadata field specifications
//! shared by normalization (`normalize.rs`) and drift severity classification (`diff.rs`).

/// Canonical semantic metadata keys tracked across diagram, IaC, and AWS sources.
pub const TRACKED_SEMANTIC_FIELDS: &[&str] = &[
    "storage_encrypted",
    "encrypted",
    "multi_az",
    "publicly_accessible",
    "public_access_block",
    "backup_retention_period",
    "ingress_cidr",
    "desired_count",
    "https_only",
    "guardrail_id",
    "guardrails_enabled",
    "invocation_logging_enabled",
    "logging_destination",
    "max_tokens_budget",
    "authorizer_type",
    "throttling_rate_limit",
    "throttling_burst_limit",
    "throttling_enabled",
    "origin_access_control",
    "oac_enabled",
    "oac_bucket_policy",
    "waf_web_acl_id",
    "waf_enabled",
    "az_count",
    "availability_zones",
    "subnet_ids",
    "availability_zone",
];

/// Declarative specification for a tracked semantic field.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SemanticFieldSpec {
    pub(crate) canonical: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) high_severity: bool,
    pub(crate) uppercase: bool,
}

pub(crate) const SEMANTIC_FIELD_SPECS: &[SemanticFieldSpec] = &[
    SemanticFieldSpec {
        canonical: "storage_encrypted",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "encrypted",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "multi_az",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "publicly_accessible",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "public_access_block",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "backup_retention_period",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "ingress_cidr",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "desired_count",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "https_only",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "guardrail_id",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "guardrails_enabled",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "invocation_logging_enabled",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "logging_destination",
        aliases: &[
            "log_group_name",
            "log_destination_arn",
            "logging_s3_bucket",
            "s3_bucket",
        ],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "max_tokens_budget",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "authorizer_type",
        aliases: &[],
        high_severity: true,
        uppercase: true,
    },
    SemanticFieldSpec {
        canonical: "throttling_rate_limit",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "throttling_burst_limit",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "throttling_enabled",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "origin_access_control",
        aliases: &["origin_access_control_id", "oac_id"],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "oac_enabled",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "oac_bucket_policy",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "waf_web_acl_id",
        aliases: &["web_acl_id"],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "waf_enabled",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "az_count",
        aliases: &[],
        high_severity: true,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "availability_zones",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "subnet_ids",
        aliases: &["subnets"],
        high_severity: false,
        uppercase: false,
    },
    SemanticFieldSpec {
        canonical: "availability_zone",
        aliases: &[],
        high_severity: false,
        uppercase: false,
    },
];

pub(crate) fn spec_for_field(field: &str) -> Option<&'static SemanticFieldSpec> {
    SEMANTIC_FIELD_SPECS
        .iter()
        .find(|spec| spec.canonical == field)
}

pub(crate) fn is_high_severity_semantic_field(field: &str) -> bool {
    spec_for_field(field).is_some_and(|spec| spec.high_severity)
}

pub(crate) fn semantic_aliases_for(canonical_key: &str) -> &'static [&'static str] {
    spec_for_field(canonical_key)
        .map(|spec| spec.aliases)
        .unwrap_or(&[])
}

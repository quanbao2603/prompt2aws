/// Stable machine-readable diagnostic codes emitted by `p2a-validator`.
pub mod validator_codes {
    pub const UNKNOWN_CATALOG_ENTRY: &str = "VALIDATOR_UNKNOWN_CATALOG_ENTRY";
    pub const UNKNOWN_CURATED_RULE: &str = "VALIDATOR_UNKNOWN_CURATED_RULE";
    pub const MISSING_CATALOG_REF: &str = "VALIDATOR_MISSING_CATALOG_REF";
    pub const LEGACY_CATALOG_ID: &str = "VALIDATOR_LEGACY_CATALOG_ID";
    pub const INVALID_CONTAINER_HIERARCHY: &str = "VALIDATOR_INVALID_CONTAINER_HIERARCHY";
    pub const INVALID_AWS_SCOPE: &str = "VALIDATOR_INVALID_AWS_SCOPE";
    pub const MISSING_VPC_BOUNDARY: &str = "VALIDATOR_MISSING_VPC_BOUNDARY";
    pub const CONTEXTUAL_VPC_PLACEMENT: &str = "VALIDATOR_CONTEXTUAL_VPC_PLACEMENT";
    pub const BP_PUBLIC_DATABASE: &str = "VALIDATOR_BP_PUBLIC_DATABASE";
    pub const BP_MISSING_NAT_OR_ENDPOINT: &str = "VALIDATOR_BP_MISSING_NAT_OR_ENDPOINT";
    pub const BP_ISOLATED_NODE: &str = "VALIDATOR_BP_ISOLATED_NODE";
    pub const BP_EMPTY_CONTAINER: &str = "VALIDATOR_BP_EMPTY_CONTAINER";
    pub const BP_ORPHAN_AWS_NODE: &str = "VALIDATOR_BP_ORPHAN_AWS_NODE";
    pub const BP_VERBOSE_EDGE_LABEL: &str = "VALIDATOR_BP_VERBOSE_EDGE_LABEL";
    pub const BP_VERBOSE_NODE_LABEL: &str = "VALIDATOR_BP_VERBOSE_NODE_LABEL";
    pub const BP_VERBOSE_CONTAINER_LABEL: &str = "VALIDATOR_BP_VERBOSE_CONTAINER_LABEL";
    pub const BP_VERBOSE_SUBTITLE: &str = "VALIDATOR_BP_VERBOSE_SUBTITLE";
    pub const BP_DUPLICATE_ACTOR_LABEL: &str = "VALIDATOR_BP_DUPLICATE_ACTOR_LABEL";
    pub const BP_MIXED_EXTERNAL_CONTAINER: &str = "VALIDATOR_BP_MIXED_EXTERNAL_CONTAINER";
    pub const BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER: &str =
        "VALIDATOR_BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER";
    pub const BP_PLURAL_IAM_SINGLE_TARGET: &str = "VALIDATOR_BP_PLURAL_IAM_SINGLE_TARGET";
    pub const BP_SINGULAR_IAM_MULTI_COMPUTE: &str = "VALIDATOR_BP_SINGULAR_IAM_MULTI_COMPUTE";
    pub const BP_IAM_DIRECT_TO_TARGET_SERVICE: &str = "VALIDATOR_BP_IAM_DIRECT_TO_TARGET_SERVICE";
    pub const BP_ORCHESTRATOR_MISSING_EVIDENCE_READ: &str =
        "VALIDATOR_BP_ORCHESTRATOR_MISSING_EVIDENCE_READ";
    pub const BP_EXTERNAL_NODE_INSIDE_AWS_BOUNDARY: &str =
        "VALIDATOR_BP_EXTERNAL_NODE_INSIDE_AWS_BOUNDARY";
    pub const BP_GLOBAL_SERVICE_INSIDE_REGION: &str = "VALIDATOR_BP_GLOBAL_SERVICE_INSIDE_REGION";
    pub const BP_MISATTRIBUTED_SECRET_EDGE: &str = "VALIDATOR_BP_MISATTRIBUTED_SECRET_EDGE";
    pub const AMBIGUOUS_BOUNDARY: &str = "VALIDATOR_AMBIGUOUS_BOUNDARY";
    pub const DESCRIPTION_PRESERVATION_LIMIT: &str = "VALIDATOR_DESCRIPTION_PRESERVATION_LIMIT";
    pub const UNSUPPORTED_QUALITY_REPAIR: &str = "VALIDATOR_UNSUPPORTED_QUALITY_REPAIR";
    pub const NON_STRING_DESCRIPTION_METADATA: &str = "VALIDATOR_NON_STRING_DESCRIPTION_METADATA";
}

/// §1.3 AI-quality label target thresholds (Unicode scalar counts via `.chars().count()`).
///
/// These thresholds are non-blocking best-practice targets (`Severity::Warning`), never schema errors.
pub mod quality_targets {
    /// Target maximum Unicode scalar count for a node label (`<= 28`).
    pub const NODE_LABEL_MAX_CHARS: usize = 28;
    /// Target maximum Unicode scalar count for a container label (`<= 32`).
    pub const CONTAINER_LABEL_MAX_CHARS: usize = 32;
    /// Target maximum Unicode scalar count for a node or container subtitle (`<= 24`).
    pub const SUBTITLE_MAX_CHARS: usize = 24;
    /// Target maximum Unicode scalar count for an edge label (`<= 42`).
    pub const EDGE_LABEL_MAX_CHARS: usize = 42;
}

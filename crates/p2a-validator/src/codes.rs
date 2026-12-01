/// Stable diagnostic codes emitted by `p2a-validator`.
pub mod validator_codes {
    // Layer 2: Catalog resolution
    pub const UNKNOWN_CATALOG_ENTRY: &str = "VALIDATOR_UNKNOWN_CATALOG_ENTRY";
    pub const UNKNOWN_CURATED_RULE: &str = "VALIDATOR_UNKNOWN_CURATED_RULE";
    pub const MISSING_CATALOG_REF: &str = "VALIDATOR_MISSING_CATALOG_REF";

    // Layer 3: AWS hierarchy & scope legality
    pub const INVALID_CONTAINER_HIERARCHY: &str = "VALIDATOR_INVALID_CONTAINER_HIERARCHY";
    pub const INVALID_AWS_SCOPE: &str = "VALIDATOR_INVALID_AWS_SCOPE";
    pub const MISSING_VPC_BOUNDARY: &str = "VALIDATOR_MISSING_VPC_BOUNDARY";
    pub const CONTEXTUAL_VPC_PLACEMENT: &str = "VALIDATOR_CONTEXTUAL_VPC_PLACEMENT";

    // Layer 4: Best-practice warnings (never blocking)
    pub const BP_PUBLIC_DATABASE: &str = "VALIDATOR_BP_PUBLIC_DATABASE";
    pub const BP_MISSING_NAT_OR_ENDPOINT: &str = "VALIDATOR_BP_MISSING_NAT_OR_ENDPOINT";
    pub const BP_ISOLATED_NODE: &str = "VALIDATOR_BP_ISOLATED_NODE";
}

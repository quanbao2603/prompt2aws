//! Declarative AWS service descriptors, classifier rules, and cloud/container mappings (`S3-1`).
//!
//! Serves as the pure Single Source of Truth (SSOT) inside `p2a-catalog` so downstream domain
//! crates (`p2a-well-architected`, `p2a-validator`, `p2a-export`, `p2a-simulation`, `p2a-adapters`)
//! never duplicate AWS service classifications or hardcoded token lists.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use p2a_schema::{AwsScope, ContainerKind, NodeKind};
use serde::{Deserialize, Serialize};

use crate::error::{catalog_error_codes, CatalogError};

/// Embedded declarative AWS service descriptors and classifier tables.
pub const EMBEDDED_SERVICE_DESCRIPTORS_YAML: &str =
    include_str!("../data/service_descriptors.yaml");

pub const SUPPORTED_DESCRIPTOR_SCHEMA_VERSION: u32 = 1;

static EMBEDDED_DESCRIPTOR_DOC: OnceLock<Result<ServiceDescriptorDocument, String>> =
    OnceLock::new();

/// Semantic architectural role of an AWS service, resource, or external actor.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ServiceRole {
    Compute,
    ServerlessCompute,
    ContainerCompute,
    Database,
    Cache,
    Storage,
    Queue,
    Notification,
    EventBus,
    EdgeNetwork,
    LoadBalancer,
    SecurityIdentity,
    Iam,
    ObservabilityLogging,
    AlarmMonitoring,
    ManagementConfig,
    Analytics,
    AiMl,
    AiGuardrail,
    Migration,
    Iot,
    DeveloperTools,
    CodeRepo,
    Networking,
    Actor,
    External,
    GroupContainer,
    #[default]
    Other,
}

/// Pure SVG fallback glyph classification when no SVG asset is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackIconRole {
    Badge,
    Actor,
    Code,
    ExternalSystem,
}

/// Canonical container group classification matching `ContainerKind` for catalog asset lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerGroupKind {
    AwsCloud,
    AwsAccount,
    Region,
    Vpc,
    AvailabilityZone,
    PublicSubnet,
    PrivateSubnet,
    SecurityGroup,
    AutoScalingGroup,
    ComponentGroup,
    OnPremises,
    ExternalZone,
}

impl ContainerGroupKind {
    /// Converts a schema [`ContainerKind`] to [`ContainerGroupKind`], returning `None` for custom kinds.
    pub fn from_container_kind(kind: &ContainerKind) -> Option<Self> {
        match kind {
            ContainerKind::AwsCloud => Some(Self::AwsCloud),
            ContainerKind::AwsAccount => Some(Self::AwsAccount),
            ContainerKind::Region => Some(Self::Region),
            ContainerKind::Vpc => Some(Self::Vpc),
            ContainerKind::AvailabilityZone => Some(Self::AvailabilityZone),
            ContainerKind::PublicSubnet => Some(Self::PublicSubnet),
            ContainerKind::PrivateSubnet => Some(Self::PrivateSubnet),
            ContainerKind::SecurityGroup => Some(Self::SecurityGroup),
            ContainerKind::AutoScalingGroup => Some(Self::AutoScalingGroup),
            ContainerKind::ComponentGroup => Some(Self::ComponentGroup),
            ContainerKind::OnPremises => Some(Self::OnPremises),
            ContainerKind::ExternalZone => Some(Self::ExternalZone),
            ContainerKind::Custom(_) => None,
        }
    }
}

/// Baseline simulation parameters attached declaratively to an AWS service descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SimulationProfileDefaults {
    pub latency_ms: Option<f64>,
    pub cold_start_enabled: Option<bool>,
    pub concurrency_limit: Option<u32>,
    pub cache_hit_rate_pct: Option<f64>,
    pub queue_max_depth: Option<u32>,
    pub requests_per_second: Option<f64>,
}

/// Declarative AWS service/resource semantic descriptor (Single Source of Truth).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AwsServiceDescriptor {
    pub id: String,
    pub entry_id: Option<String>,
    pub slug: String,
    pub aliases: Vec<String>,
    pub service_role: ServiceRole,
    pub is_database: bool,
    pub is_relational_database: bool,
    pub is_compute: bool,
    pub is_logging: bool,
    pub is_iam: bool,
    pub is_public_entry: bool,
    pub is_private_egress: bool,
    pub is_actor: bool,
    pub is_storage: bool,
    pub is_messaging: bool,
    pub is_ai_inference: bool,
    pub is_stateful: bool,
    pub default_simulation_profile: Option<SimulationProfileDefaults>,
    pub pricing_service_code: Option<String>,
    pub default_tf_type: Option<String>,
    pub default_cfn_type: Option<String>,
    pub iac_types: Vec<String>,
    pub container_group_kind: Option<ContainerGroupKind>,
    pub fallback_role: Option<FallbackIconRole>,
    pub classification_tags: Vec<String>,
}

impl AwsServiceDescriptor {
    /// Returns `true` when this descriptor carries `tag` (ASCII case-insensitive).
    pub fn has_tag(&self, tag: &str) -> bool {
        self.classification_tags
            .iter()
            .any(|t| t.eq_ignore_ascii_case(tag))
    }
}

/// Declarative group-icon resolution rule for a [`ContainerGroupKind`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerGroupSpec {
    pub kind: ContainerGroupKind,
    pub primary_entry_id: String,
    #[serde(default)]
    pub invert_dark_variant: bool,
    #[serde(default)]
    pub fallback_light_asset: Option<String>,
    #[serde(default)]
    pub fallback_dark_asset: Option<String>,
    #[serde(default)]
    pub secondary_entry_ids: Vec<String>,
    #[serde(default)]
    pub fallback_assets: Vec<String>,
}

/// Canonical container placement target for cloud discovery resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudPlacementHint {
    Cloud,
    Region,
    SubnetOrVpc,
}

/// Mapping from a normalized `(service, kind)` cloud resource pair to canonical schema/catalog identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudResourceMapping {
    pub service: String,
    pub kind: String,
    pub entry_id: String,
    pub node_kind: NodeKind,
    pub scope: AwsScope,
    pub placement: CloudPlacementHint,
}

/// Declarative container-image disambiguation rules for [`CatalogRegistry::resolve_smart_with_subtitle`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContainerImageClassifierRules {
    pub target_entry_id: String,
    pub alias_query: String,
    pub hint_phrases: Vec<String>,
    pub slug_substrings: Vec<String>,
    pub fallback_slug: String,
    pub fallback_categories: Vec<String>,
}

/// Declarative rules identifying non-AWS external tools, VCS repos, and synthetic actors.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NonAwsExternalRules {
    pub exact_tools: Vec<String>,
    pub aws_bypass_prefixes: Vec<String>,
    pub vcs_prefixes: Vec<String>,
    pub synthetic_exact: Vec<String>,
    pub synthetic_prefixes: Vec<String>,
    pub synthetic_suffixes: Vec<String>,
    pub external_prefixes: Vec<String>,
    pub external_suffixes: Vec<String>,
    pub external_exact: Vec<String>,
    pub test_caller_prefix: String,
    pub test_caller_suffix: String,
    pub other_channels_prefixes: Vec<String>,
    pub other_channels_suffix: String,
}

/// Declarative fallback token tables for pure SVG non-AWS node glyph classification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FallbackRoleTokens {
    pub aws_slug_prefixes: Vec<String>,
    pub repo_tokens: Vec<String>,
    pub code_tokens: Vec<String>,
    pub user_tokens: Vec<String>,
}

/// All declarative token/alias/category tables shared across catalog resolution, archive building, and SVG export.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassifierRules {
    pub container_image: ContainerImageClassifierRules,
    pub explicit_resource_phrases: Vec<String>,
    pub non_aws_external: NonAwsExternalRules,
    pub fallback_role_tokens: FallbackRoleTokens,
    pub archive_service_aliases: BTreeMap<String, String>,
    pub category_display_names: BTreeMap<String, String>,
}

/// Top-level YAML contract for `crates/p2a-catalog/data/service_descriptors.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceDescriptorDocument {
    pub schema_version: u32,
    pub classifier_rules: ClassifierRules,
    pub container_groups: Vec<ContainerGroupSpec>,
    pub cloud_resource_mappings: Vec<CloudResourceMapping>,
    pub services: Vec<AwsServiceDescriptor>,
}

/// Parses a `service_descriptors.yaml` document and validates its schema version.
pub fn parse_service_descriptors_yaml(
    input: &str,
) -> Result<ServiceDescriptorDocument, CatalogError> {
    let options = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
        strict_booleans: true,
    };
    let doc: ServiceDescriptorDocument = serde_saphyr::from_str_with_options(input, options)
        .map_err(|err| CatalogError::Parse {
            code: catalog_error_codes::PARSE_RULES_YAML,
            message: err.to_string(),
        })?;
    if doc.schema_version != SUPPORTED_DESCRIPTOR_SCHEMA_VERSION {
        return Err(CatalogError::UnsupportedSchemaVersion {
            code: catalog_error_codes::SCHEMA_VERSION_UNSUPPORTED,
            found: doc.schema_version,
        });
    }
    Ok(doc)
}

/// Returns the cached embedded [`ServiceDescriptorDocument`].
pub fn embedded_descriptor_document() -> Result<&'static ServiceDescriptorDocument, CatalogError> {
    let cached = EMBEDDED_DESCRIPTOR_DOC.get_or_init(|| {
        parse_service_descriptors_yaml(EMBEDDED_SERVICE_DESCRIPTORS_YAML)
            .map_err(|err| err.to_string())
    });
    match cached {
        Ok(doc) => Ok(doc),
        Err(msg) => Err(CatalogError::Parse {
            code: catalog_error_codes::PARSE_RULES_YAML,
            message: msg.clone(),
        }),
    }
}

//! Pure `ArchitectureBlueprint` schema, coordinate/XML/secret firewall, and normalizer (`B7-1`).

mod parser;
mod validator;

use serde::{Deserialize, Serialize};

use crate::error::{ai_error_codes, AiError};
use parser::deserialize_priority;

pub use parser::parse_and_validate_blueprint;
pub use validator::validate_and_normalize_blueprint;

pub(super) fn wire_err(msg: impl Into<String>) -> AiError {
    AiError::WireContract {
        code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
        message: msg.into(),
    }
}

pub const MAX_BLUEPRINT_PAGES: usize = 4;
pub const MAX_BLUEPRINT_REQUIREMENTS: usize = 40;
pub const MAX_ESTIMATED_NODES_PER_PAGE: usize = 45;
pub const MAX_SHARED_BOUNDARY_REFS: usize = 24;
pub const MAX_CROSS_PAGE_LINKS: usize = 32;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementPriority {
    #[default]
    Hard,
    Soft,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecRequirement {
    pub id: String,
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_priority")]
    pub priority: RequirementPriority,
    #[serde(default)]
    pub section_hint: Option<usize>,
    #[serde(default)]
    pub expected_services: Vec<String>,
    pub target_page_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedPage {
    pub page_id: String,
    pub page_name: String,
    #[serde(default)]
    pub tier_focus: String,
    #[serde(default)]
    pub section_indices: Vec<usize>,
    #[serde(default)]
    pub estimated_services: Vec<String>,
    #[serde(default)]
    pub shared_boundary_refs: Vec<String>,
}

/// Blueprint-only cross-page integration metadata (NEVER serialized into topology edges).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossPageLink {
    pub from_page: String,
    pub from_service: String,
    pub to_page: String,
    pub to_service: String,
    pub protocol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintSourceSection {
    pub index: usize,
    pub heading: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureBlueprint {
    pub project_summary: String,
    pub requirements: Vec<SpecRequirement>,
    pub pages: Vec<PlannedPage>,
    #[serde(default)]
    pub cross_page_links: Vec<CrossPageLink>,
    #[serde(default)]
    pub source_sections: Vec<BlueprintSourceSection>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub ambiguities: Vec<String>,
    #[serde(default)]
    pub unknown_services: Vec<String>,
    #[serde(default)]
    pub blueprint_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LongSpecProvenance {
    pub source_digest: String,
    pub section_manifest_digest: String,
    pub prompt_contract_version: String,
    pub budget: crate::budget::EffectiveLongSpecBudget,
    pub catalog_content_hash: String,
    pub ruleset_hash: String,
    pub used_fallback_single_page: bool,
    pub cumulative_tokens: u32,
}

//! Pure 4-layer architecture and AWS scope validator (`p2a-validator`).
//!
//! Runs deterministically with zero I/O, network, or document mutation:
//! 1. Schema & graph invariants (`p2a-schema`)
//! 2. Catalog entry resolution & curated-rule fallback warnings (`p2a-catalog`)
//! 3. AWS container hierarchy & scope placement rules (`Global / Regional / VPC / AZ / Subnet`)
//! 4. Best-practice warnings (strictly separated from blocking errors)

pub mod aws_scope;
pub mod best_practices;
pub mod catalog_check;
pub mod codes;
pub mod context;
pub mod metadata;
mod quality_checks;
pub mod registry;
mod text_helpers;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitectureDocument, ValidationReport};

pub use aws_scope::{
    allowed_parent_kinds_for, container_allowed_parent_kinds, resolve_valid_container_parent,
    ContainerParentResolutionError,
};
pub use codes::{quality_targets, validator_codes};
pub use registry::{ValidationContext, ValidationLayer, ValidationRule, ValidationRuleRegistry};

/// Configuration toggles for `ArchitectureValidator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidatorOptions {
    /// Elevates strict AWS constraints (such as missing VPC boundary or missing catalog_ref on
    /// AWS service nodes) from Warning to blocking Error.
    pub strict_aws: bool,
    /// Emits Layer 4 best-practice warnings (always non-blocking).
    pub include_best_practices: bool,
}

impl Default for ValidatorOptions {
    fn default() -> Self {
        Self {
            strict_aws: false,
            include_best_practices: true,
        }
    }
}

/// Stateless architecture validator backed by a `CatalogRegistry` and [`ValidationRuleRegistry`].
#[derive(Debug)]
pub struct ArchitectureValidator<'a> {
    registry: &'a CatalogRegistry,
    rules: ValidationRuleRegistry,
}

impl<'a> ArchitectureValidator<'a> {
    pub fn new(registry: &'a CatalogRegistry) -> Self {
        Self {
            registry,
            rules: ValidationRuleRegistry::default_aws_rules(),
        }
    }

    /// Constructs a validator with a customized [`ValidationRuleRegistry`] (`S3-3`).
    pub fn with_rule_registry(
        registry: &'a CatalogRegistry,
        rules: ValidationRuleRegistry,
    ) -> Self {
        Self { registry, rules }
    }

    /// Mutable access to customize registered or disabled rules cleanly.
    pub fn rules_mut(&mut self) -> &mut ValidationRuleRegistry {
        &mut self.rules
    }

    /// Validates `doc` across all 4 layers without mutating `doc`.
    pub fn validate(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        self.rules.validate(doc, self.registry, options)
    }
}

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

use p2a_catalog::CatalogRegistry;
use p2a_schema::{validate_document, ArchitectureDocument, ValidationReport};

pub use aws_scope::{
    allowed_parent_kinds_for, container_allowed_parent_kinds, resolve_valid_container_parent,
    ContainerParentResolutionError,
};
pub use codes::{quality_targets, validator_codes};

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

/// Stateless architecture validator backed by a `CatalogRegistry`.
#[derive(Debug)]
pub struct ArchitectureValidator<'a> {
    registry: &'a CatalogRegistry,
}

impl<'a> ArchitectureValidator<'a> {
    pub fn new(registry: &'a CatalogRegistry) -> Self {
        Self { registry }
    }

    /// Validates `doc` across all 4 layers without mutating `doc`.
    pub fn validate(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        // Layer 1: Schema & structural graph invariants
        let mut report = validate_document(doc);

        let doc_strict_aws = options.strict_aws
            || doc
                .profiles
                .aws
                .as_ref()
                .is_some_and(|cfg| cfg.strict_scope_validation);

        for (page_idx, page) in doc.pages.iter().enumerate() {
            let page_path = format!("pages[{page_idx}]");
            let ctx = context::PageContext::build(page);
            let aws_active = ctx.is_aws_profile_active();

            metadata::validate_metadata(&ctx, &page_path, &mut report);

            // Layer 2: Catalog resolution (runs for any node with a catalog_ref)
            catalog_check::validate_catalog_refs(
                &ctx,
                &page_path,
                self.registry,
                aws_active,
                doc_strict_aws,
                &mut report,
            );

            // Layer 4 (shared): Diagram-quality checks applicable across all profiles
            if options.include_best_practices {
                best_practices::validate_shared_best_practices(&ctx, &page_path, &mut report);
            }

            // Layers 3 & 4 (AWS): AWS scope & AWS best-practice checks (only on AWS-active pages)
            if aws_active {
                aws_scope::validate_aws_scope(
                    &ctx,
                    &page_path,
                    self.registry,
                    doc_strict_aws,
                    &mut report,
                );
                if options.include_best_practices {
                    best_practices::validate_best_practices_with_registry(
                        &ctx,
                        &page_path,
                        self.registry,
                        &mut report,
                    );
                }
            }
        }

        report
    }
}

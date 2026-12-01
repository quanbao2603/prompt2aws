//! Pure-Rust multi-layer architecture validator (`p2a-validator`).
//!
//! Runs 4 deterministic, read-only layers without mutating input documents:
//! 1. Schema & graph invariants (`p2a-schema`)
//! 2. Catalog resolution & curated-rule fallback reporting (`p2a-catalog`)
//! 3. AWS container hierarchy & scope legality (`Global / Regional / VPC / AZ / Subnet`)
//! 4. AWS best-practice warnings (strictly separated from blocking errors)

pub mod aws_scope;
pub mod best_practices;
pub mod catalog_check;
pub mod codes;
pub mod context;

pub use codes::validator_codes;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{validate_document, ArchitectureDocument, ValidationReport};
use serde::{Deserialize, Serialize};

/// Configurable validation policy flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatorOptions {
    /// When true, upgrades missing VPC boundary on VPC/Subnet-scoped services and missing
    /// `catalog_ref` on AWS service nodes from `Warning` to blocking `Error`.
    pub strict_aws: bool,
}

/// Stateless architecture validator bound to a `CatalogRegistry`.
#[derive(Debug)]
pub struct ArchitectureValidator<'a> {
    registry: &'a CatalogRegistry,
}

impl<'a> ArchitectureValidator<'a> {
    pub fn new(registry: &'a CatalogRegistry) -> Self {
        Self { registry }
    }

    /// Runs all 4 validation layers without mutating `doc`.
    pub fn validate(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        // Layer 1: Schema & structural graph invariants
        let mut report = validate_document(doc);

        let effective_strict = options.strict_aws
            || doc
                .profiles
                .aws
                .as_ref()
                .is_some_and(|aws| aws.strict_scope_validation);
        let effective_opts = ValidatorOptions {
            strict_aws: effective_strict,
        };

        for (page_idx, page) in doc.pages.iter().enumerate() {
            let page_path = format!("pages[{page_idx}]");
            let ctx = context::PageContext::build(page);

            // Layer 2: Catalog resolution & fallback check
            catalog_check::validate_catalog_refs(
                &ctx,
                &page_path,
                self.registry,
                effective_opts,
                &mut report,
            );

            // Layer 3: AWS container hierarchy & node scope legality
            aws_scope::validate_aws_scope(
                &ctx,
                &page_path,
                self.registry,
                effective_opts,
                &mut report,
            );

            // Layer 4: Non-blocking best-practice warnings
            best_practices::validate_best_practices(&ctx, &page_path, &mut report);
        }

        report
    }
}

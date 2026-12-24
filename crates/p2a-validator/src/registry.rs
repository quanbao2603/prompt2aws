//! Open/Closed 4-layer validation rule trait & extensible rule registry (`S3-3`).

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{validate_document, ArchitectureDocument, ValidationReport};

use crate::context::PageContext;
use crate::{aws_scope, best_practices, catalog_check, metadata, quality_checks, ValidatorOptions};

/// Ordered architectural validation layer (`ADR-024`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValidationLayer {
    SchemaInvariants = 1,
    CatalogResolution = 2,
    AwsScope = 3,
    BestPracticesAndQuality = 4,
}

/// Shared per-page validation context passed into [`ValidationRule::validate_page`].
#[derive(Debug)]
pub struct ValidationContext<'a> {
    pub doc: &'a ArchitectureDocument,
    pub page_index: usize,
    pub page_path: &'a str,
    pub page_ctx: &'a PageContext<'a>,
    pub catalog: &'a CatalogRegistry,
    pub options: ValidatorOptions,
    pub doc_strict_aws: bool,
    pub aws_active: bool,
}

/// Open/Closed trait for page-level validation rules (`S3-3`).
///
/// Register additional rules on [`ValidationRuleRegistry::register`] without modifying the core
/// validator pipeline.
pub trait ValidationRule: Send + Sync {
    fn id(&self) -> &'static str;
    fn layer(&self) -> ValidationLayer;
    fn is_enabled(&self, _ctx: &ValidationContext<'_>) -> bool {
        true
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport);
}

/// Extensible Open/Closed validation pipeline covering Layers 1–4.
pub struct ValidationRuleRegistry {
    rules: Vec<Box<dyn ValidationRule>>,
    disabled_ids: BTreeSet<String>,
}

impl std::fmt::Debug for ValidationRuleRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<&str> = self.rules.iter().map(|r| r.id()).collect();
        f.debug_struct("ValidationRuleRegistry")
            .field("rules", &ids)
            .field("disabled_ids", &self.disabled_ids)
            .finish()
    }
}

impl Default for ValidationRuleRegistry {
    fn default() -> Self {
        Self::default_aws_rules()
    }
}

impl ValidationRuleRegistry {
    /// Creates an empty rule registry (still enforces Layer 1 schema invariants on `validate`).
    pub fn new() -> Self {
        Self {
            rules: Vec::new(),
            disabled_ids: BTreeSet::new(),
        }
    }

    /// Creates the canonical default 4-layer AWS & diagram-quality ruleset.
    pub fn default_aws_rules() -> Self {
        Self::new()
            .with_rule(SchemaMetadataRule)
            .with_rule(CatalogRefsRule)
            .with_rule(SharedQualityChecksRule)
            .with_rule(AwsScopeRule)
            .with_rule(PublicDatabaseRule)
            .with_rule(PrivateSubnetEgressRule)
            .with_rule(IsolatedNodesRule)
            .with_rule(CwLogsToAlarmEdgeRule)
            .with_rule(IamHygieneRule)
            .with_rule(OrphanAwsNodesRule)
            .with_rule(GlobalServicesScopeRule)
    }

    /// Appends a rule implementation to the registry.
    pub fn register(&mut self, rule: impl ValidationRule + 'static) {
        self.rules.push(Box::new(rule));
    }

    /// Builder-style helper to register a rule and return `self`.
    pub fn with_rule(mut self, rule: impl ValidationRule + 'static) -> Self {
        self.register(rule);
        self
    }

    /// Disables a registered rule by ID without removing built-in defaults.
    pub fn disable(&mut self, rule_id: impl Into<String>) {
        self.disabled_ids.insert(rule_id.into());
    }

    /// Returns registered rules in evaluation order.
    pub fn rules(&self) -> &[Box<dyn ValidationRule>] {
        &self.rules
    }

    /// Validates `doc` against Layer 1 schema invariants and all enabled registered rules.
    pub fn validate(
        &self,
        doc: &ArchitectureDocument,
        catalog: &CatalogRegistry,
        options: ValidatorOptions,
    ) -> ValidationReport {
        let mut report = validate_document(doc);

        let doc_strict_aws = options.strict_aws
            || doc
                .profiles
                .aws
                .as_ref()
                .is_some_and(|cfg| cfg.strict_scope_validation);

        for (page_idx, page) in doc.pages.iter().enumerate() {
            let page_path = format!("pages[{page_idx}]");
            let page_ctx = PageContext::build(page);
            let aws_active = page_ctx.is_aws_profile_active();
            let vctx = ValidationContext {
                doc,
                page_index: page_idx,
                page_path: &page_path,
                page_ctx: &page_ctx,
                catalog,
                options,
                doc_strict_aws,
                aws_active,
            };

            for rule in &self.rules {
                if self.disabled_ids.contains(rule.id()) || !rule.is_enabled(&vctx) {
                    continue;
                }
                rule.validate_page(&vctx, &mut report);
            }
        }

        report
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SchemaMetadataRule;

impl ValidationRule for SchemaMetadataRule {
    fn id(&self) -> &'static str {
        "layer1-metadata"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::SchemaInvariants
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        metadata::validate_metadata(ctx.page_ctx, ctx.page_path, report);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CatalogRefsRule;

impl ValidationRule for CatalogRefsRule {
    fn id(&self) -> &'static str {
        "layer2-catalog-refs"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::CatalogResolution
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        catalog_check::validate_catalog_refs(
            ctx.page_ctx,
            ctx.page_path,
            ctx.catalog,
            ctx.aws_active,
            ctx.doc_strict_aws,
            report,
        );
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SharedQualityChecksRule;

impl ValidationRule for SharedQualityChecksRule {
    fn id(&self) -> &'static str {
        "layer4-shared-quality"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.options.include_best_practices
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        best_practices::validate_shared_best_practices_with_registry(
            ctx.page_ctx,
            ctx.page_path,
            ctx.catalog,
            report,
        );
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AwsScopeRule;

impl ValidationRule for AwsScopeRule {
    fn id(&self) -> &'static str {
        "layer3-aws-scope"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::AwsScope
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.aws_active
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        aws_scope::validate_aws_scope(
            ctx.page_ctx,
            ctx.page_path,
            ctx.catalog,
            ctx.doc_strict_aws,
            report,
        );
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PublicDatabaseRule;

impl ValidationRule for PublicDatabaseRule {
    fn id(&self) -> &'static str {
        "layer4-aws-public-database"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.aws_active && ctx.options.include_best_practices
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        best_practices::check_public_databases(ctx.page_ctx, ctx.page_path, ctx.catalog, report);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PrivateSubnetEgressRule;

impl ValidationRule for PrivateSubnetEgressRule {
    fn id(&self) -> &'static str {
        "layer4-aws-private-egress"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.aws_active && ctx.options.include_best_practices
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        best_practices::check_private_subnet_egress(
            ctx.page_ctx,
            ctx.page_path,
            ctx.catalog,
            report,
        );
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct IsolatedNodesRule;

impl ValidationRule for IsolatedNodesRule {
    fn id(&self) -> &'static str {
        "layer4-aws-isolated-nodes"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.aws_active && ctx.options.include_best_practices
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        best_practices::check_isolated_nodes(ctx.page_ctx, ctx.page_path, report);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CwLogsToAlarmEdgeRule;

impl ValidationRule for CwLogsToAlarmEdgeRule {
    fn id(&self) -> &'static str {
        "layer4-aws-cw-logs-alarm-edge"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.aws_active && ctx.options.include_best_practices
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        best_practices::check_cw_logs_to_alarm_edges(
            ctx.page_ctx,
            ctx.page_path,
            ctx.catalog,
            report,
        );
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct IamHygieneRule;

impl ValidationRule for IamHygieneRule {
    fn id(&self) -> &'static str {
        "layer4-aws-iam-hygiene"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.aws_active && ctx.options.include_best_practices
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        quality_checks::validate_iam_hygiene(ctx.page_ctx, ctx.page_path, ctx.catalog, report);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct OrphanAwsNodesRule;

impl ValidationRule for OrphanAwsNodesRule {
    fn id(&self) -> &'static str {
        "layer4-aws-orphan-nodes"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.aws_active && ctx.options.include_best_practices
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        quality_checks::validate_orphan_aws_nodes(ctx.page_ctx, ctx.page_path, ctx.catalog, report);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct GlobalServicesScopeRule;

impl ValidationRule for GlobalServicesScopeRule {
    fn id(&self) -> &'static str {
        "layer4-aws-global-services"
    }
    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }
    fn is_enabled(&self, ctx: &ValidationContext<'_>) -> bool {
        ctx.aws_active && ctx.options.include_best_practices
    }
    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        quality_checks::check_global_services_inside_region(
            ctx.page_ctx,
            ctx.page_path,
            ctx.catalog,
            report,
        );
    }
}

use p2a_catalog::{AwsServiceDescriptor, CatalogRegistry, ServiceRole};
use p2a_schema::{parse_yaml, ValidationIssue, ValidationReport};
use p2a_validator::{
    validator_codes, ArchitectureValidator, ValidationContext, ValidationLayer, ValidationRule,
    ValidationRuleRegistry, ValidatorOptions,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

struct CustomTagRequirementRule;

impl ValidationRule for CustomTagRequirementRule {
    fn id(&self) -> &'static str {
        "custom-require-data-classification"
    }

    fn layer(&self) -> ValidationLayer {
        ValidationLayer::BestPracticesAndQuality
    }

    fn validate_page(&self, ctx: &ValidationContext<'_>, report: &mut ValidationReport) {
        for (idx, node) in ctx.page_ctx.page.topology.nodes.iter().enumerate() {
            if ctx.catalog.is_database_node(node) && !node.metadata.contains_key("classification") {
                report.push(ValidationIssue::warning(
                    "VALIDATOR_CUSTOM_DATA_CLASSIFICATION",
                    format!("{}.topology.nodes[{idx}]", ctx.page_path),
                    format!("database '{}' missing metadata.classification", node.id),
                ));
            }
        }
    }
}

#[test]
fn validation_rule_registry_supports_custom_rules_and_selective_disabling() -> TestResult {
    let mut catalog = CatalogRegistry::from_embedded()?;
    catalog.register_descriptor(AwsServiceDescriptor {
        id: "amazon-q-db".to_string(),
        slug: "amazon-q-db".to_string(),
        service_role: ServiceRole::Database,
        is_database: true,
        classification_tags: vec!["database".to_string()],
        ..Default::default()
    });

    let doc = parse_yaml(GOLDEN_AWS)?;

    let mut rules = ValidationRuleRegistry::default_aws_rules();
    rules.register(CustomTagRequirementRule);

    let validator = ArchitectureValidator::with_rule_registry(&catalog, rules);
    let report = validator.validate(&doc, ValidatorOptions::default());
    assert!(report
        .issues
        .iter()
        .any(|i| i.code == "VALIDATOR_CUSTOM_DATA_CLASSIFICATION"));

    let mut selective = ValidationRuleRegistry::default_aws_rules();
    selective.disable("layer4-aws-isolated-nodes");
    let v_sel = ArchitectureValidator::with_rule_registry(&catalog, selective);
    let sel_report = v_sel.validate(&doc, ValidatorOptions::default());
    assert!(!sel_report
        .issues
        .iter()
        .any(|i| i.code == validator_codes::BP_ISOLATED_NODE));
    Ok(())
}

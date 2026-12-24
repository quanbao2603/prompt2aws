use std::collections::BTreeMap;

use p2a_catalog::{AwsServiceDescriptor, CatalogRegistry, ServiceRole};
use p2a_schema::{
    apply_topology_patch, parse_yaml, CatalogEntryKind, CatalogRef, Node, NodeKind,
    PatchApplyOutcome, AWS_CATALOG_ID,
};
use p2a_well_architected::autofix::merge_node_metadata_op;
use p2a_well_architected::{
    make_finding_id, review_architecture_with_catalog, AutoFixContext, AutoFixEligibilityContext,
    AutoFixPlan, Confidence, FindingEvidence, FindingSeverity, FindingSource, FindingStatus,
    Pillar, RemediationStep, ReviewFinding, ReviewOptions, RuleEvalContext, RuleRegistry,
    WellArchitectedError, WellArchitectedRule,
};
use serde_json::json;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug, Default, Clone, Copy)]
struct CustomOwnerTagRule;

impl WellArchitectedRule for CustomOwnerTagRule {
    fn id(&self) -> &'static str {
        "OPS-CUSTOM-OWNER-TAG-001"
    }

    fn pillar(&self) -> Pillar {
        Pillar::OperationalExcellence
    }

    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        !ctx.all_nodes.is_empty()
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        matches!(ctx.finding.status, FindingStatus::Open)
            && ctx
                .target_node
                .is_some_and(|n| !n.metadata.contains_key("owner_locked"))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in &ctx.all_nodes {
            if !ctx.catalog.node_has_classification(n, "owner_tag_required") {
                continue;
            }
            if n.metadata.contains_key("owner_team") {
                continue;
            }
            let affected = vec![n.id.clone()];
            out.push(ReviewFinding {
                finding_id: make_finding_id(self.id(), &affected),
                rule_id: self.id().to_string(),
                pillar: self.pillar(),
                severity: FindingSeverity::Medium,
                status: FindingStatus::Open,
                affected_ids: affected,
                title: format!("Custom service '{}' missing owner_team tag", n.label),
                rationale: "Custom governance check triggered via CatalogRegistry descriptor tag."
                    .to_string(),
                evidence: vec![FindingEvidence {
                    element_id: n.id.clone(),
                    field: "metadata.owner_team".to_string(),
                    observed: "<missing>".to_string(),
                    expected: "platform-team".to_string(),
                }],
                remediation: vec![RemediationStep {
                    step: "Set metadata.owner_team".to_string(),
                    target_id: Some(n.id.clone()),
                    iac_hint: None,
                }],
                confidence: Confidence::High,
                source_fingerprint: ctx.topology_fingerprint.to_string(),
                rule_version: "1.0".to_string(),
                active_waiver_id: None,
                waiver_note: None,
                autofix_available: false,
                source: FindingSource::DesignTimeRule,
                rule_default_severity: None,
                authority: None,
            });
        }
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        let (page, node) = match ctx.target_node() {
            Ok(pair) => pair,
            Err(err) => return Some(Err(err)),
        };
        let op = merge_node_metadata_op(node, &[("owner_team", json!("platform-team"))]);
        Some(Ok(ctx.build_plan(
            &page.id,
            format!("Assign owner_team to '{}'", node.label),
            "External rule autofix executed without editing core autofix dispatch.".to_string(),
            vec![op],
        )))
    }
}

#[test]
fn custom_external_rule_with_autofix_and_custom_catalog_works_end_to_end() -> TestResult {
    let mut catalog = CatalogRegistry::from_embedded()?;
    catalog.register_descriptor(AwsServiceDescriptor {
        id: "amazon-q-custom".to_string(),
        entry_id: Some("service:ai:amazon-q-custom".to_string()),
        slug: "amazon-q-custom".to_string(),
        service_role: ServiceRole::Database,
        is_database: true,
        is_stateful: true,
        classification_tags: vec!["database".to_string(), "owner_tag_required".to_string()],
        ..Default::default()
    });

    let mut doc = parse_yaml(GOLDEN_AWS)?;
    let target_page = &mut doc.pages[0];
    let public_subnet_id = target_page
        .topology
        .containers
        .iter()
        .find(|c| matches!(c.kind, p2a_schema::ContainerKind::PublicSubnet))
        .map(|c| c.id.clone());
    target_page.topology.nodes.push(Node {
        id: "custom_q_db".to_string(),
        kind: NodeKind::Service,
        label: "Custom Q Data".to_string(),
        subtitle: None,
        parent: public_subnet_id,
        catalog_ref: Some(CatalogRef {
            catalog_id: AWS_CATALOG_ID.to_string(),
            entry_id: "service:ai:amazon-q-custom".to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("ai".to_string()),
            slug: "amazon-q-custom".to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata: BTreeMap::from([("publicly_accessible".to_string(), json!(true))]),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    });

    let mut registry = RuleRegistry::default_aws_rules();
    registry.register(CustomOwnerTagRule);
    assert!(registry.is_autofix_supported("OPS-CUSTOM-OWNER-TAG-001"));

    let opts = ReviewOptions::default();
    let report = registry.evaluate_with_catalog(&doc, &opts, &catalog)?;

    let custom_finding = report
        .findings
        .iter()
        .find(|f| f.rule_id == "OPS-CUSTOM-OWNER-TAG-001")
        .ok_or("custom rule emitted finding")?;
    assert!(custom_finding.autofix_available);

    assert!(report.findings.iter().any(|f| {
        f.rule_id == "SEC-PUBLIC-DATABASE-001"
            && f.affected_ids.iter().any(|id| id == "custom_q_db")
    }));

    let plan =
        registry.propose_autofix_with_catalog(&doc, &custom_finding.finding_id, &opts, &catalog)?;
    assert!(plan.requires_approval);
    assert_eq!(plan.rule_id, "OPS-CUSTOM-OWNER-TAG-001");

    let outcome = apply_topology_patch(&doc, &plan.patch)?;
    let patched_doc = match outcome {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    let post = review_architecture_with_catalog(&patched_doc, &opts, &catalog)?;
    assert!(!post
        .findings
        .iter()
        .any(|f| f.finding_id == custom_finding.finding_id));
    assert!(post
        .findings
        .iter()
        .any(|f| f.rule_id == "SEC-PUBLIC-DATABASE-001"));
    Ok(())
}

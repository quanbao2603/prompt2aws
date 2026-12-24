//! DynamoDB reliability rules (`REL-DYNAMODB-PITR-001`).

use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{is_dynamodb, meta_bool, rule_def, SingleElementFinding};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct DynamoDbPitrRule;

impl WellArchitectedRule for DynamoDbPitrRule {
    fn id(&self) -> &'static str {
        "REL-DYNAMODB-PITR-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "DynamoDB tables should enable Point-in-Time Recovery (PITR)",
            "Enabling DynamoDB PITR provides continuous per-second backups to protect against accidental writes or deletes.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_dynamodb(n, ctx.catalog))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_dynamodb(n, ctx.catalog))
        {
            let pitr = meta_bool(
                &n.metadata,
                &["pitr_enabled", "point_in_time_recovery", "backup_enabled"],
            );
            if pitr == Some(true) {
                continue;
            }
            let (status, severity, conf, obs, msg) = if pitr == Some(false) {
                (
                    FindingStatus::Open,
                    FindingSeverity::Medium,
                    Confidence::High,
                    "false",
                    "disables Point-in-Time Recovery (PITR)",
                )
            } else {
                (
                    FindingStatus::Unknown,
                    FindingSeverity::Unknown,
                    Confidence::Low,
                    "<missing>",
                    "PITR status is unknown",
                )
            };
            out.push(
                SingleElementFinding {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity,
                    status,
                    confidence: conf,
                    element_id: &n.id,
                    title: format!("DynamoDB table '{}' {msg}", n.label),
                    rationale: "Without PITR, accidental item overwrites or table corruptions cannot be restored to a prior second.",
                    field: "metadata.pitr_enabled",
                    observed: obs.to_string(),
                    expected: "pitr_enabled=true",
                    remediation_step: "Enable point_in_time_recovery { enabled = true } on the DynamoDB table.",
                    iac_hint: Some("point_in_time_recovery { enabled = true }"),
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

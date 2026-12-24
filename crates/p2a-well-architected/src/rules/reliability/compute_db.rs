//! Reliability rules for databases, NAT gateways, and compute replicas.

use p2a_schema::{ContainerKind, Node};

use crate::autofix::{reliability_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_compute_node, is_nat, is_relational_db, meta_bool, meta_u64, rule_def, FindingDraft,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct MultiAzDatabaseRule;

impl WellArchitectedRule for MultiAzDatabaseRule {
    fn id(&self) -> &'static str {
        "REL-MULTI-AZ-MISSING-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "Production databases should enable Multi-AZ failover",
            "Relational databases serving production traffic should configure multi_az = true.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_relational_db(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(reliability_fixes::fix_multi_az_database(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_relational_db(n, ctx.catalog))
        {
            match meta_bool(&n.metadata, &["multi_az"]) {
                Some(true) => {}
                Some(false) => out.push(
                    FindingDraft {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        affected_ids: vec![n.id.clone()],
                        title: format!("Relational database '{}' runs in Single-AZ mode", n.label),
                        rationale: "Single-AZ RDS instances experience extended downtime during AZ failures or maintenance.".to_string(),
                        evidence: vec![FindingEvidence {
                            element_id: n.id.clone(),
                            field: "metadata.multi_az".to_string(),
                            observed: "false".to_string(),
                            expected: "true".to_string(),
                        }],
                        remediation: vec![RemediationStep {
                            step: "Enable Multi-AZ deployment across at least two private subnets."
                                .to_string(),
                            target_id: Some(n.id.clone()),
                            iac_hint: Some("multi_az = true".to_string()),
                        }],
                        confidence: Confidence::High,
                    }
                    .build(ctx.topology_fingerprint),
                ),
                None => out.push(
                    FindingDraft {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        affected_ids: vec![n.id.clone()],
                        title: format!("Multi-AZ configuration for '{}' is unknown", n.label),
                        rationale:
                            "Database lacks multi_az metadata; verify failover posture explicitly."
                                .to_string(),
                        evidence: vec![FindingEvidence {
                            element_id: n.id.clone(),
                            field: "metadata.multi_az".to_string(),
                            observed: "<missing>".to_string(),
                            expected: "true".to_string(),
                        }],
                        remediation: vec![RemediationStep {
                            step: "Set multi_az: true in metadata for production workloads."
                                .to_string(),
                            target_id: Some(n.id.clone()),
                            iac_hint: Some("multi_az = true".to_string()),
                        }],
                        confidence: Confidence::Low,
                    }
                    .build(ctx.topology_fingerprint),
                ),
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DatabaseBackupRetentionRule;

impl WellArchitectedRule for DatabaseBackupRetentionRule {
    fn id(&self) -> &'static str {
        "REL-BACKUP-MISSING-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Stateful databases should define automated backup retention",
            "Configure backup_retention_period >= 7 days or DynamoDB PITR for recovery.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_relational_db(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(reliability_fixes::fix_database_backup_retention(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_relational_db(n, ctx.catalog))
        {
            match meta_u64(
                &n.metadata,
                &["backup_retention_days", "backup_retention_period"],
            ) {
                Some(days) if days >= 7 => {}
                Some(days) => out.push(
                    FindingDraft {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        affected_ids: vec![n.id.clone()],
                        title: format!(
                            "Database '{}' backup retention ({days}d) is below 7 days",
                            n.label
                        ),
                        rationale:
                            "Short or disabled backup retention limits point-in-time recovery options."
                                .to_string(),
                        evidence: vec![FindingEvidence {
                            element_id: n.id.clone(),
                            field: "metadata.backup_retention_period".to_string(),
                            observed: format!("{days} days"),
                            expected: ">= 7 days".to_string(),
                        }],
                        remediation: vec![RemediationStep {
                            step: "Configure automated backups with retention >= 7 days.".to_string(),
                            target_id: Some(n.id.clone()),
                            iac_hint: Some("backup_retention_period = 7".to_string()),
                        }],
                        confidence: Confidence::High,
                    }
                    .build(ctx.topology_fingerprint),
                ),
                None => out.push(
                    FindingDraft {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        affected_ids: vec![n.id.clone()],
                        title: format!("Backup retention for '{}' is unspecified", n.label),
                        rationale: "Database lacks backup_retention_period metadata.".to_string(),
                        evidence: vec![FindingEvidence {
                            element_id: n.id.clone(),
                            field: "metadata.backup_retention_period".to_string(),
                            observed: "<missing>".to_string(),
                            expected: ">= 7 days".to_string(),
                        }],
                        remediation: vec![RemediationStep {
                            step: "Specify backup_retention_period >= 7 in metadata or IaC."
                                .to_string(),
                            target_id: Some(n.id.clone()),
                            iac_hint: Some("backup_retention_period = 7".to_string()),
                        }],
                        confidence: Confidence::Low,
                    }
                    .build(ctx.topology_fingerprint),
                ),
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SingleAzNatGatewayRule;

impl WellArchitectedRule for SingleAzNatGatewayRule {
    fn id(&self) -> &'static str {
        "REL-NAT-SINGLE-AZ-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Single NAT Gateway creates a single-AZ egress point of failure",
            "Multi-AZ private subnets relying on a single NAT Gateway lose outbound internet if that AZ fails.",
            false,
        )
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        let nat_nodes: Vec<&Node> = ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_nat(n, ctx.catalog))
            .map(|(_, n)| *n)
            .collect();
        let az_count = ctx
            .all_containers
            .iter()
            .filter(|(_, c)| matches!(c.kind, ContainerKind::AvailabilityZone))
            .count();
        if nat_nodes.len() == 1 && az_count >= 2 {
            out.push(
                FindingDraft {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity: FindingSeverity::Medium,
                    status: FindingStatus::Open,
                    affected_ids: vec![nat_nodes[0].id.clone()],
                    title: "Single NAT Gateway serves a Multi-AZ topology".to_string(),
                    rationale: "A single NAT Gateway creates cross-AZ data transfer cost and a single-AZ egress SPOF.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: nat_nodes[0].id.clone(),
                        field: "nat_gateway_count".to_string(),
                        observed: format!("1 NAT Gateway across {az_count} AZs"),
                        expected: "1 NAT Gateway per active AZ for HA workloads".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Deploy one NAT Gateway per Availability Zone or document single-NAT cost trade-off via waiver.".to_string(),
                        target_id: Some(nat_nodes[0].id.clone()),
                        iac_hint: None,
                    }],
                    confidence: Confidence::High,
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SingleInstanceComputeRule;

impl WellArchitectedRule for SingleInstanceComputeRule {
    fn id(&self) -> &'static str {
        "REL-SINGLE-INSTANCE-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Compute workloads should avoid single-instance SPOFs",
            "EC2 or ECS compute tiers should specify desired_count >= 2 or Auto Scaling Group protection.",
            false,
        )
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(reliability_fixes::fix_single_instance_compute(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_compute_node(n, ctx.catalog))
        {
            if let Some(count) = meta_u64(&n.metadata, &["desired_count", "instance_count"]) {
                if count <= 1 {
                    out.push(
                        FindingDraft {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Medium,
                            status: FindingStatus::Open,
                            affected_ids: vec![n.id.clone()],
                            title: format!(
                                "Compute workload '{}' has desired_count = {count}",
                                n.label
                            ),
                            rationale:
                                "Single compute instances are vulnerable to host or AZ outages."
                                    .to_string(),
                            evidence: vec![FindingEvidence {
                                element_id: n.id.clone(),
                                field: "metadata.desired_count".to_string(),
                                observed: count.to_string(),
                                expected: ">= 2 across multiple AZs".to_string(),
                            }],
                            remediation: vec![RemediationStep {
                                step: "Scale desired_count >= 2 across multiple subnets/AZs."
                                    .to_string(),
                                target_id: Some(n.id.clone()),
                                iac_hint: Some("desired_count = 2".to_string()),
                            }],
                            confidence: Confidence::High,
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
            }
        }
    }
}

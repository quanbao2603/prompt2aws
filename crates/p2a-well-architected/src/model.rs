//! Domain models for AWS Well-Architected reviews, security/cost guardrails, and policy waivers.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Six official pillars of the AWS Well-Architected Framework.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum WellArchitectedPillar {
    OperationalExcellence,
    Security,
    Reliability,
    PerformanceEfficiency,
    CostOptimization,
    Sustainability,
}

impl WellArchitectedPillar {
    /// Canonical evaluation and reporting order of all 6 AWS Well-Architected pillars.
    pub const ALL: [Self; 6] = [
        Self::OperationalExcellence,
        Self::Security,
        Self::Reliability,
        Self::PerformanceEfficiency,
        Self::CostOptimization,
        Self::Sustainability,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OperationalExcellence => "operational_excellence",
            Self::Security => "security",
            Self::Reliability => "reliability",
            Self::PerformanceEfficiency => "performance_efficiency",
            Self::CostOptimization => "cost_optimization",
            Self::Sustainability => "sustainability",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::OperationalExcellence => "Operational Excellence",
            Self::Security => "Security",
            Self::Reliability => "Reliability",
            Self::PerformanceEfficiency => "Performance Efficiency",
            Self::CostOptimization => "Cost Optimization",
            Self::Sustainability => "Sustainability",
        }
    }
}

/// Severity classification for architecture findings and guardrails.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FindingSeverity {
    Critical,
    High,
    Medium,
    Low,
    Info,
    Unknown,
}

impl FindingSeverity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Info => "info",
            Self::Unknown => "unknown",
        }
    }
}

/// Lifecycle status of a finding; missing metadata yields `Unknown` (never silently `Resolved`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    Open,
    Acknowledged,
    Waived,
    Resolved,
    NotApplicable,
    Unknown,
}

impl FindingStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Acknowledged => "acknowledged",
            Self::Waived => "waived",
            Self::Resolved => "resolved",
            Self::NotApplicable => "not_applicable",
            Self::Unknown => "unknown",
        }
    }
}

/// Confidence level of a finding based on available semantic/cloud/IaC metadata.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

/// Concrete machine-inspectable evidence backing a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FindingEvidence {
    pub element_id: String,
    pub field: String,
    pub observed: String,
    pub expected: String,
}

/// Actionable remediation step (advisory only; never auto-mutates topology or cloud).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemediationStep {
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iac_hint: Option<String>,
}

/// Deterministic Well-Architected / Security / Cost guardrail finding (§3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArchitectureFinding {
    pub finding_id: String,
    pub rule_id: String,
    pub pillar: WellArchitectedPillar,
    pub severity: FindingSeverity,
    pub status: FindingStatus,
    pub affected_ids: Vec<String>,
    pub title: String,
    pub rationale: String,
    pub evidence: Vec<FindingEvidence>,
    pub remediation: Vec<RemediationStep>,
    pub confidence: Confidence,
    pub source_fingerprint: String,
    pub rule_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_waiver_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiver_note: Option<String>,
    #[serde(default)]
    pub autofix_available: bool,
}

/// Time-bounded policy exception (§3.2). Expired waivers revert findings to `Open` without deletion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyWaiver {
    pub waiver_id: String,
    pub finding_id: String,
    pub reason: String,
    pub owner: String,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
    pub approved_by: String,
    pub source_revision: u64,
}

/// Versioned metadata entry for a built-in rule in the rule catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleDefinition {
    pub rule_id: String,
    pub version: String,
    pub pillar: WellArchitectedPillar,
    pub default_severity: FindingSeverity,
    pub title: String,
    pub description: String,
    pub guardrail: bool,
}

/// Evaluation options passed to the Well-Architected & guardrail engine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewOptions {
    /// Current Unix timestamp (seconds) supplied by caller (keeps core pure & deterministic).
    pub now_epoch_secs: u64,
    /// Optional monthly USD budget threshold for `COST-BUDGET-EXCEEDED-001`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_usd: Option<f64>,
    /// Optional pre-computed offline monthly cost estimate (USD) from pricing engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_monthly_usd: Option<f64>,
    /// Optional list of node IDs that could not be priced (`COST-UNKNOWN-PRICING-001`).
    #[serde(default)]
    pub unpriced_node_ids: Vec<String>,
    /// Optional active waivers to evaluate against findings.
    #[serde(default)]
    pub waivers: Vec<PolicyWaiver>,
    /// When true, include `NotApplicable` rules explicitly in the report for full audit trace.
    #[serde(default)]
    pub include_not_applicable: bool,
    /// Strict guardrail mode treats `Critical` and `High` open findings as blocking.
    #[serde(default)]
    pub strict_guardrails: bool,
}

/// Aggregated counts for quick dashboard/CLI/MCP triage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewSummary {
    pub total_findings: usize,
    pub open_count: usize,
    pub unknown_count: usize,
    pub waived_count: usize,
    pub expired_waivers_count: usize,
    pub not_applicable_count: usize,
    pub blocking_guardrails: usize,
    pub by_severity: BTreeMap<String, usize>,
    pub by_pillar: BTreeMap<String, usize>,
}

/// Complete deterministic Well-Architected & Guardrails evaluation report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArchitectureReviewReport {
    pub engine_version: String,
    pub ruleset_version: String,
    pub ruleset_hash: String,
    pub document_id: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub strict_guardrails: bool,
    pub guardrail_passed: bool,
    pub summary: ReviewSummary,
    pub findings: Vec<ArchitectureFinding>,
}

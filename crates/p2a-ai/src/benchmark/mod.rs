//! Pure deterministic Vision reconstruction benchmark types, scorer v2, and suite reporting.
//!
//! Zero OS, filesystem, network, or async runtime dependencies (`wasm32` clean).

pub mod report;
pub mod scorer;

use std::fmt;

use p2a_schema::model::{ContainerKind, NodeKind};
use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};

pub use report::{aggregate_suite_report, render_markdown_report};
pub use scorer::VisionBenchmarkScorer;

/// Expected semantic container in a Vision benchmark ground truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedContainer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub kind: ContainerKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// Expected semantic node in a Vision benchmark ground truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedNode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub slug: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<NodeKind>,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// Expected semantic edge between two expected nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedEdge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(default)]
    pub source_label_or_slug: String,
    #[serde(default)]
    pub target_label_or_slug: String,
    #[serde(default)]
    pub bidirectional: bool,
}

/// Ground truth topology expectations for a single Vision benchmark case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionGroundTruth {
    pub case_id: String,
    #[serde(default)]
    pub containers: Vec<ExpectedContainer>,
    #[serde(default)]
    pub nodes: Vec<ExpectedNode>,
    #[serde(default)]
    pub edges: Vec<ExpectedEdge>,
}

/// Complete Vision benchmark fixture case with metadata and ground truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionBenchmarkCase {
    pub id: String,
    pub description: String,
    pub ground_truth: VisionGroundTruth,
}

/// Precision, Recall, and F1 metrics for one scored element class.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrecisionRecallF1 {
    pub matched: usize,
    pub predicted: usize,
    pub expected: usize,
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
}

impl PrecisionRecallF1 {
    /// Computes deterministic Precision, Recall, and F1 from counts.
    pub fn from_counts(matched: usize, predicted: usize, expected: usize) -> Self {
        let div = |d, o| {
            if d > 0 {
                matched as f64 / d as f64
            } else {
                f64::from(o == 0)
            }
        };
        let (precision, recall) = (div(predicted, expected), div(expected, predicted));
        let f1 = if precision + recall == 0.0 {
            0.0
        } else {
            2.0 * precision * recall / (precision + recall)
        };
        Self {
            matched,
            predicted,
            expected,
            precision,
            recall,
            f1,
        }
    }
}

/// Deterministic Vision reconstruction quality report for an `ArchitectureDocument`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisionBenchmarkReport {
    pub case_id: String,
    pub containers: PrecisionRecallF1,
    pub nodes: PrecisionRecallF1,
    pub edges: PrecisionRecallF1,
    pub isolated_node_count: usize,
    pub direction_warnings: Vec<String>,
    pub overall_f1: f64,
    #[serde(default)]
    pub extra_edges_count: usize,
    #[serde(default)]
    pub missing_nodes: Vec<String>,
    #[serde(default)]
    pub extra_nodes: Vec<String>,
    #[serde(default)]
    pub pass1_overall_f1: Option<f64>,
    #[serde(default)]
    pub pass2_overall_f1: Option<f64>,
    #[serde(default)]
    pub pass_delta_f1: Option<f64>,
    #[serde(default)]
    pub elapsed_ms: Option<u64>,
    #[serde(default)]
    pub total_tokens: Option<u32>,
}

/// Benchmark evaluation tier separating primary diagrams (A), stress variants (B), and extreme inputs (C).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BenchmarkTier {
    #[serde(rename = "A")]
    TierA,
    #[serde(rename = "B")]
    TierB,
    #[serde(rename = "C")]
    TierC,
}

impl BenchmarkTier {
    /// Canonical single-letter tier code (`"A"`, `"B"`, or `"C"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TierA => "A",
            Self::TierB => "B",
            Self::TierC => "C",
        }
    }
}

impl fmt::Display for BenchmarkTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Single image entry in `fixtures/vision-benchmark/real/manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionBenchmarkManifestEntry {
    pub case_id: String,
    pub image_file: String,
    pub tier: BenchmarkTier,
    #[serde(default)]
    pub is_preflight: bool,
    #[serde(default)]
    pub expected_file: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub notes: String,
}

/// Manifest describing a multi-tier Vision benchmark suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionBenchmarkManifest {
    pub schema_version: u32,
    pub suite_id: String,
    #[serde(default)]
    pub cases: Vec<VisionBenchmarkManifestEntry>,
}

/// Raw execution telemetry & predicted document(s) for one benchmark case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisionBenchmarkCaseInput {
    pub case_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub predicted: Option<ArchitectureDocument>,
    #[serde(default)]
    pub pass1_predicted: Option<ArchitectureDocument>,
    #[serde(default)]
    pub elapsed_ms: Option<u64>,
    #[serde(default)]
    pub total_tokens: Option<u32>,
    #[serde(default)]
    pub rounds_used: Option<u8>,
    #[serde(default)]
    pub validation_errors: usize,
    #[serde(default)]
    pub validation_warnings: usize,
    #[serde(default)]
    pub error: Option<String>,
}

/// Scored execution record for a single benchmark case within a suite report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisionBenchmarkCaseRun {
    pub case_id: String,
    pub image_file: String,
    pub tier: BenchmarkTier,
    #[serde(default)]
    pub is_preflight: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub report: Option<VisionBenchmarkReport>,
    #[serde(default)]
    pub elapsed_ms: Option<u64>,
    #[serde(default)]
    pub total_tokens: Option<u32>,
    #[serde(default)]
    pub rounds_used: Option<u8>,
    #[serde(default)]
    pub validation_errors: usize,
    #[serde(default)]
    pub validation_warnings: usize,
    #[serde(default)]
    pub error: Option<String>,
}

/// Aggregate metrics for one benchmark tier (`A`, `B`, or `C`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisionBenchmarkTierSummary {
    pub tier: BenchmarkTier,
    pub total_cases: usize,
    pub scored_cases: usize,
    pub passed_cases: usize,
    pub failed_cases: usize,
    pub mean_container_f1: f64,
    pub mean_node_f1: f64,
    pub mean_edge_f1: f64,
    pub mean_overall_f1: f64,
    pub total_isolated_nodes: usize,
    pub total_direction_warnings: usize,
    pub total_extra_edges: usize,
    pub validation_retry_rate: f64,
    pub mean_pass1_f1: Option<f64>,
    pub mean_pass2_f1: Option<f64>,
    pub mean_pass_delta_f1: Option<f64>,
    pub total_elapsed_ms: u64,
    pub total_tokens: u64,
}

/// Complete multi-tier Vision benchmark suite report ready for JSON & Markdown export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisionBenchmarkSuiteReport {
    pub suite_id: String,
    pub phase: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    pub tiers: Vec<VisionBenchmarkTierSummary>,
    pub cases: Vec<VisionBenchmarkCaseRun>,
}

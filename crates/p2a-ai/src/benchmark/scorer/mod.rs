//! Deterministic Vision reconstruction Scorer v2 (`crates/p2a-ai/src/benchmark/scorer`).
//!
//! Zero OS, filesystem, network, or async runtime dependencies (pure core).

mod semantic_checks;
mod topology_metrics;

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitectureDocument, Topology};

use crate::benchmark::{VisionBenchmarkReport, VisionGroundTruth};
use semantic_checks::{label_score, score_node_pair, toks};
use topology_metrics::{collect_node_diffs, match_bipartite, score_edges};

/// Pure deterministic scorer comparing a predicted `ArchitectureDocument` against `VisionGroundTruth`.
#[derive(Debug, Clone, Copy, Default)]
pub struct VisionBenchmarkScorer;

impl VisionBenchmarkScorer {
    /// Scores the active (first) page of `predicted` against `expected`.
    pub fn score(
        predicted: &ArchitectureDocument,
        expected: &VisionGroundTruth,
    ) -> VisionBenchmarkReport {
        Self::score_with_telemetry(predicted, None, expected, None, None)
    }

    /// Scores `predicted` (and optional Pass-1 baseline `pass1_predicted`) with runtime telemetry.
    pub fn score_with_telemetry(
        predicted: &ArchitectureDocument,
        pass1_predicted: Option<&ArchitectureDocument>,
        expected: &VisionGroundTruth,
        elapsed_ms: Option<u64>,
        total_tokens: Option<u32>,
    ) -> VisionBenchmarkReport {
        let empty = Topology::default();
        let topo = predicted.pages.first().map_or(&empty, |p| &p.topology);
        let (containers, _) = match_bipartite(&topo.containers, &expected.containers, |p, e| {
            if p.kind != e.kind {
                return 0;
            }
            label_score(
                &toks(&p.label, p.subtitle.as_deref(), &[]),
                &e.label,
                &e.aliases,
                false,
            )
        });
        let (nodes, node_pairs) = match_bipartite(&topo.nodes, &expected.nodes, score_node_pair);
        let id_map: BTreeMap<&str, usize> = node_pairs
            .iter()
            .filter_map(|&(ei, pi)| topo.nodes.get(pi).map(|p| (p.id.as_str(), ei)))
            .collect();
        let (edges, direction_warnings) = score_edges(topo, expected, &id_map);
        let extra_edges_count = topo.edges.len().saturating_sub(edges.matched);
        let (missing_nodes, extra_nodes) =
            collect_node_diffs(&topo.nodes, &expected.nodes, &node_pairs);
        let touched: BTreeSet<&str> = topo
            .edges
            .iter()
            .flat_map(|e| [e.from.as_str(), e.to.as_str()])
            .collect();
        let isolated_node_count = topo
            .nodes
            .iter()
            .filter(|n| !touched.contains(n.id.as_str()))
            .count();
        let overall_f1 = (containers.f1 + nodes.f1 + edges.f1) / 3.0;
        let (pass1_overall_f1, pass2_overall_f1, pass_delta_f1) = match pass1_predicted {
            Some(p1) => {
                let p1_f1 = Self::score(p1, expected).overall_f1;
                (Some(p1_f1), Some(overall_f1), Some(overall_f1 - p1_f1))
            }
            None => (None, None, None),
        };
        VisionBenchmarkReport {
            case_id: expected.case_id.clone(),
            containers,
            nodes,
            edges,
            isolated_node_count,
            direction_warnings,
            overall_f1,
            extra_edges_count,
            missing_nodes,
            extra_nodes,
            pass1_overall_f1,
            pass2_overall_f1,
            pass_delta_f1,
            elapsed_ms,
            total_tokens,
        }
    }
}

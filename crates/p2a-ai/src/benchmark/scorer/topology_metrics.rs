use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{EdgeDirection, Node, NodeKind};
use p2a_schema::Topology;

use crate::benchmark::{ExpectedEdge, ExpectedNode, PrecisionRecallF1, VisionGroundTruth};

use super::semantic_checks::{has_role_key, normalize_token, slug_match};

pub(super) fn collect_node_diffs(
    predicted: &[Node],
    expected: &[ExpectedNode],
    pairs: &[(usize, usize)],
) -> (Vec<String>, Vec<String>) {
    let mut matched_e = vec![false; expected.len()];
    let mut matched_p = vec![false; predicted.len()];
    for &(ei, pi) in pairs {
        if let Some(slot) = matched_e.get_mut(ei) {
            *slot = true;
        }
        if let Some(slot) = matched_p.get_mut(pi) {
            *slot = true;
        }
    }
    let fmt_label = |label: &str, subtitle: Option<&str>| match subtitle
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sub) => format!("{label} ({sub})"),
        None => label.to_string(),
    };
    let missing = expected
        .iter()
        .enumerate()
        .filter(|(i, _)| !matched_e[*i])
        .map(|(_, n)| fmt_label(&n.label, n.subtitle.as_deref()))
        .collect();
    let extra = predicted
        .iter()
        .enumerate()
        .filter(|(i, _)| !matched_p[*i])
        .map(|(_, n)| fmt_label(&n.label, n.subtitle.as_deref()))
        .collect();
    (missing, extra)
}

pub(super) fn match_bipartite<P, E>(
    predicted: &[P],
    expected: &[E],
    score_fn: impl Fn(&P, &E) -> u8,
) -> (PrecisionRecallF1, Vec<(usize, usize)>) {
    let mut cands = Vec::new();
    for (ei, e) in expected.iter().enumerate() {
        for (pi, p) in predicted.iter().enumerate() {
            let s = score_fn(p, e);
            if s > 0 {
                cands.push((s, ei, pi));
            }
        }
    }
    cands.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let (mut ue, mut up, mut pairs) = (
        vec![false; expected.len()],
        vec![false; predicted.len()],
        Vec::new(),
    );
    for (_, ei, pi) in cands {
        if !ue[ei] && !up[pi] {
            ue[ei] = true;
            up[pi] = true;
            pairs.push((ei, pi));
        }
    }
    (
        PrecisionRecallF1::from_counts(pairs.len(), predicted.len(), expected.len()),
        pairs,
    )
}

struct ResolvedExpectedEdge {
    src: Option<usize>,
    dst: Option<usize>,
    bidirectional: bool,
}

fn resolve_expected_edge(nodes: &[ExpectedNode], edge: &ExpectedEdge) -> ResolvedExpectedEdge {
    let resolve_end = |id: Option<&str>, fallback: &str| {
        if let Some(eid) = id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(idx) = nodes
                .iter()
                .position(|n| n.id.as_deref().is_some_and(|nid| nid == eid))
            {
                return Some(idx);
            }
        }
        resolve_exp(nodes, fallback)
    };
    ResolvedExpectedEdge {
        src: resolve_end(edge.source_id.as_deref(), &edge.source_label_or_slug),
        dst: resolve_end(edge.target_id.as_deref(), &edge.target_label_or_slug),
        bidirectional: edge.bidirectional,
    }
}

pub(super) fn score_edges(
    topo: &Topology,
    expected: &VisionGroundTruth,
    id_map: &BTreeMap<&str, usize>,
) -> (PrecisionRecallF1, Vec<String>) {
    let resolved: Vec<ResolvedExpectedEdge> = expected
        .edges
        .iter()
        .map(|e| resolve_expected_edge(&expected.nodes, e))
        .collect();
    let (mut used, mut matched) = (vec![false; resolved.len()], 0usize);
    let ends = |f: &str, t: &str| id_map.get(f).copied().zip(id_map.get(t).copied());
    let by_id: BTreeMap<&str, &Node> = topo.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let (mut warns, mut seen) = (Vec::new(), BTreeSet::new());
    let mut push = |m: String| {
        if seen.insert(m.clone()) {
            warns.push(m);
        }
    };

    for e in &topo.edges {
        let hit = match (e.direction, ends(&e.from, &e.to)) {
            (EdgeDirection::Bidirectional, Some((u, v))) => resolved
                .iter()
                .enumerate()
                .position(|(i, r)| {
                    !used[i]
                        && r.bidirectional
                        && ((r.src == Some(u) && r.dst == Some(v))
                            || (r.src == Some(v) && r.dst == Some(u)))
                })
                .or_else(|| {
                    resolved.iter().enumerate().position(|(i, r)| {
                        !used[i] && !r.bidirectional && r.src == Some(u) && r.dst == Some(v)
                    })
                }),
            (EdgeDirection::OneWay, Some((u, v))) => {
                resolved.iter().enumerate().position(|(i, r)| {
                    !used[i] && !r.bidirectional && r.src == Some(u) && r.dst == Some(v)
                })
            }
            _ => None,
        };

        if let Some(ei) = hit {
            used[ei] = true;
            matched += 1;
        } else if e.direction == EdgeDirection::OneWay {
            if let Some((u, v)) = ends(&e.from, &e.to) {
                let fl = by_id
                    .get(e.from.as_str())
                    .map_or(e.from.as_str(), |n| n.label.as_str());
                let tl = by_id
                    .get(e.to.as_str())
                    .map_or(e.to.as_str(), |n| n.label.as_str());
                let expects_bidir = resolved.iter().any(|r| {
                    r.bidirectional
                        && ((r.src == Some(u) && r.dst == Some(v))
                            || (r.src == Some(v) && r.dst == Some(u)))
                });
                if expects_bidir {
                    push(format!(
                        "expected bidirectional edge between '{fl}' and '{tl}', got one-way edge '{}' ('{fl}' -> '{tl}')",
                        e.id
                    ));
                } else if resolved
                    .iter()
                    .any(|r| !r.bidirectional && r.src == Some(v) && r.dst == Some(u))
                {
                    push(format!(
                        "reversed edge '{}': predicted '{}' -> '{}', expected '{}' -> '{}'",
                        e.id, fl, tl, tl, fl
                    ));
                }
            }
        }
        if e.direction == EdgeDirection::OneWay {
            if let (Some(&fn_), Some(&tn)) = (by_id.get(e.from.as_str()), by_id.get(e.to.as_str()))
            {
                let passive = fn_.kind == NodeKind::Database
                    || has_role_key(
                        fn_,
                        "dynamodb s3 rds aurora neptune elasticache redshift efs config cloudwatch cloudtrail cur",
                    );
                let compute = has_role_key(
                    tn,
                    "appsync api-gateway fargate ecs eks lambda ec2 alb nlb elb cloudfront waf step-functions codebuild",
                );
                if passive && compute {
                    push(format!(
                        "suspicious edge direction '{}': passive/audit node '{}' ('{}') originates edge toward compute/API node '{}' ('{}')",
                        e.id, fn_.id, fn_.label, tn.id, tn.label
                    ));
                }
            }
        }
    }
    (
        PrecisionRecallF1::from_counts(matched, topo.edges.len(), expected.edges.len()),
        warns,
    )
}

fn resolve_exp(nodes: &[ExpectedNode], query: &str) -> Option<usize> {
    let nq = normalize_token(query);
    if nq.is_empty() {
        return None;
    }
    if let Some(i) = nodes.iter().position(|n| normalize_token(&n.label) == nq) {
        return Some(i);
    }
    if let Some(i) = nodes
        .iter()
        .position(|n| n.aliases.iter().any(|a| normalize_token(a) == nq))
    {
        return Some(i);
    }
    nodes
        .iter()
        .position(|n| slug_match(&normalize_token(&n.slug), &nq))
}

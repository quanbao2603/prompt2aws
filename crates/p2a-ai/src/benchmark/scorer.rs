//! Deterministic Vision reconstruction Scorer v2 (`crates/p2a-ai/src/benchmark/scorer.rs`).
//!
//! Zero OS, filesystem, network, or async runtime dependencies (`wasm32` clean).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{EdgeDirection, Node, NodeKind};
use p2a_schema::{ArchitectureDocument, Topology};

use crate::benchmark::{
    ExpectedEdge, ExpectedNode, PrecisionRecallF1, VisionBenchmarkReport, VisionGroundTruth,
};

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

fn score_node_pair(p: &Node, e: &ExpectedNode) -> u8 {
    let es = normalize_token(&e.slug);
    let is_non_aws_kind = matches!(e.kind, Some(NodeKind::ExternalSystem | NodeKind::Actor));
    let non_aws_slug =
        es.is_empty() || matches!(es.as_str(), "external" | "external system" | "actor");
    let non_aws_match = is_non_aws_kind
        && (non_aws_slug
            || (p.catalog_ref.is_none()
                && matches!(p.kind, NodeKind::ExternalSystem | NodeKind::Actor)));

    if non_aws_match {
        let p_is_non_aws =
            matches!(p.kind, NodeKind::ExternalSystem | NodeKind::Actor) || p.catalog_ref.is_none();
        if !p_is_non_aws {
            return 0;
        }
        return node_match_score(p, e);
    }

    if es.is_empty() || !node_slugs(p).iter().any(|ps| slug_match(ps, &es)) {
        return 0;
    }
    node_match_score(p, e)
}

fn node_match_score(p: &Node, e: &ExpectedNode) -> u8 {
    let extra = p
        .catalog_ref
        .as_ref()
        .map_or(&[][..], |c| c.aliases.as_slice());
    let p_toks = toks(&p.label, p.subtitle.as_deref(), extra);
    let base = label_score(&p_toks, &e.label, &e.aliases, true);
    let p_sub = p
        .subtitle
        .as_deref()
        .map(normalize_token)
        .filter(|s| !s.is_empty());
    let e_sub = e
        .subtitle
        .as_deref()
        .map(normalize_token)
        .filter(|s| !s.is_empty());

    match e_sub {
        Some(esub) => {
            let p_lbl = normalize_token(&p.label);
            let e_lbl = normalize_token(&e.label);
            let combined = normalize_token(&format!("{e_lbl} {esub}"));
            if p_sub.as_deref() == Some(esub.as_str()) && base > 0 {
                base.saturating_add(10)
            } else if p_lbl == esub || p_lbl == combined || p_toks.contains(&combined) {
                9
            } else if p_sub.is_none() && p_toks.contains(&esub) {
                8
            } else if p_sub
                .as_deref()
                .is_some_and(|ps| ps.contains(&esub) || esub.contains(ps))
                && base > 0
            {
                base.saturating_add(4)
            } else if p_sub.is_none() && base > 0 {
                base.saturating_add(1)
            } else if base > 0 {
                1
            } else {
                0
            }
        }
        None => {
            if p_sub.is_none() && base > 0 {
                base.saturating_add(3)
            } else {
                base
            }
        }
    }
}

fn collect_node_diffs(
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

fn match_bipartite<P, E>(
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

fn toks(lbl: &str, sub: Option<&str>, extra: &[String]) -> Vec<String> {
    let mut out = vec![normalize_token(lbl)];
    if let Some(s) = sub {
        out.extend([normalize_token(s), normalize_token(&format!("{lbl} {s}"))]);
    }
    out.extend(extra.iter().map(|a| normalize_token(a)));
    out.retain(|s| !s.is_empty());
    out
}

fn label_score(toks: &[String], exp_lbl: &str, exp_aliases: &[String], svc: bool) -> u8 {
    let primary = normalize_token(exp_lbl);
    if toks.contains(&primary) {
        return 3;
    }
    let aliases: Vec<_> = exp_aliases.iter().map(|a| normalize_token(a)).collect();
    if toks.iter().any(|t| aliases.contains(t)) {
        return 2;
    }
    let canon = if svc { service_key } else { container_alias };
    canon(&primary)
        .filter(|&ec| toks.iter().any(|t| canon(t) == Some(ec)))
        .map_or(0, |_| 1)
}

fn node_slugs(node: &Node) -> Vec<String> {
    let mut out = match node.catalog_ref.as_ref() {
        Some(c) => {
            let mut v = vec![normalize_token(&c.slug)];
            v.extend(c.aliases.iter().map(|a| normalize_token(a)));
            if let Some(t) = c
                .service_entry_id
                .as_deref()
                .and_then(|s| s.rsplit(':').next())
            {
                v.push(normalize_token(t));
            }
            v
        }
        None => vec![
            normalize_token(node.kind.as_str()),
            normalize_token(&node.label),
        ],
    };
    out.retain(|s| !s.is_empty());
    out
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

fn score_edges(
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

fn normalize_token(raw: &str) -> String {
    let (mut out, mut sp) = (String::with_capacity(raw.len()), true);
    for ch in raw.trim().chars() {
        if ch == '&' {
            if !sp {
                out.push(' ');
            }
            out.push_str("and ");
            sp = true;
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            sp = false;
        } else if !sp {
            out.push(' ');
            sp = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn strip_aws(norm: &str) -> &str {
    norm.strip_prefix("aws ")
        .or_else(|| norm.strip_prefix("amazon "))
        .unwrap_or(norm)
}

fn slug_match(a: &str, b: &str) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && (a == b
            || strip_aws(a) == strip_aws(b)
            || matches!((service_key(a), service_key(b)), (Some(x), Some(y)) if x == y))
}

fn container_alias(norm: &str) -> Option<&'static str> {
    const TABLE: &str = "aws cloud=aws-cloud|aws=aws-cloud|vpc=vpc|virtual private cloud=vpc|virtual private cloud vpc=vpc|public subnet=public-subnet|private subnet=private-subnet|az=az|availability zone=az";
    TABLE
        .split('|')
        .filter_map(|p| p.split_once('='))
        .find(|&(k, _)| k == norm)
        .map(|(_, v)| v)
}

fn service_key(norm: &str) -> Option<&'static str> {
    const TABLE: &str = concat!(
        "s3=s3|s3 bucket=s3|simple storage service=s3|ec2=ec2|elastic compute cloud=ec2|ecs=ecs|elastic container service=ecs|",
        "eks=eks|elastic kubernetes service=eks|ecr=ecr|elastic container registry=ecr|",
        "alb=alb|application load balancer=alb|elastic load balancing application load balancer=alb|elb application load balancer=alb|",
        "nlb=nlb|network load balancer=nlb|elastic load balancing network load balancer=nlb|elb=elb|elastic load balancing=elb|",
        "rds=rds|relational database service=rds|dynamodb=dynamodb|ddb=dynamodb|apigateway=api-gateway|api gateway=api-gateway|",
        "route53=route-53|route 53=route-53|iam=iam|identity and access management=iam|kms=kms|key management service=kms|",
        "sns=sns|simple notification service=sns|sqs=sqs|simple queue service=sqs|opensearch=opensearch|opensearch service=opensearch|",
        "cur=cur|cost and usage report=cur|cost and usage report cur=cur|tools and sdks=aws-sdk|sdk=aws-sdk|",
        "vpc internet gateway=igw|internet gateway=igw|igw=igw|vpc nat gateway=nat|nat gateway=nat|nat=nat|",
        "elastic container registry image=ecr-image|container image=ecr-image|ecr image=ecr-image|users=users|user=users|",
        "quick=quicksight|quicksight=quicksight|quick sight=quicksight|",
        "cw=cloudwatch|cloudwatch=cloudwatch|acm=acm|certificate manager=acm|ssm=ssm|systems manager=ssm|parameter store=parameter-store|",
        "sso=sso|iam identity center=sso|single sign on=sso|dms=dms|database migration service=dms|",
        "firehose=firehose|kinesis data firehose=firehose|asg=auto-scaling|auto scaling=auto-scaling|ec2 auto scaling=auto-scaling|",
        "gamelift=gamelift|gamelift servers=gamelift|gamelift streams=gamelift"
    );
    let key = strip_aws(norm);
    TABLE
        .split('|')
        .filter_map(|p| p.split_once('='))
        .find(|&(k, _)| k == key)
        .map(|(_, v)| v)
}

fn has_role_key(node: &Node, keys_csv: &str) -> bool {
    node_slugs(node)
        .into_iter()
        .chain(std::iter::once(normalize_token(&node.label)))
        .any(|t| {
            let k = service_key(&t).map_or_else(|| strip_aws(&t).replace(' ', "-"), str::to_string);
            keys_csv.split(' ').any(|x| x == k)
        })
}

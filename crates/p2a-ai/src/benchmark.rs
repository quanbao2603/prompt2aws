//! Pure deterministic Vision reconstruction benchmark scorer (`u3-vision-bench`).
//!
//! Zero OS, filesystem, network, or async runtime dependencies (`wasm32` clean).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{ContainerKind, EdgeDirection, Node, NodeKind};
use p2a_schema::{ArchitectureDocument, Topology};
use serde::{Deserialize, Serialize};

/// Expected semantic container in a Vision benchmark ground truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedContainer {
    pub kind: ContainerKind,
    pub label: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// Expected semantic node in a Vision benchmark ground truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedNode {
    pub slug: String,
    pub label: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// Expected directed semantic edge between two expected nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedEdge {
    pub source_label_or_slug: String,
    pub target_label_or_slug: String,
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
}

/// Pure deterministic scorer comparing a predicted `ArchitectureDocument` against `VisionGroundTruth`.
#[derive(Debug, Clone, Copy, Default)]
pub struct VisionBenchmarkScorer;

impl VisionBenchmarkScorer {
    /// Scores the active (first) page of `predicted` against `expected`.
    pub fn score(
        predicted: &ArchitectureDocument,
        expected: &VisionGroundTruth,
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
        let (nodes, node_pairs) = match_bipartite(&topo.nodes, &expected.nodes, |p, e| {
            let es = normalize_token(&e.slug);
            if es.is_empty() || !node_slugs(p).iter().any(|ps| slug_match(ps, &es)) {
                return 0;
            }
            let extra = p
                .catalog_ref
                .as_ref()
                .map_or(&[][..], |c| c.aliases.as_slice());
            label_score(
                &toks(&p.label, p.subtitle.as_deref(), extra),
                &e.label,
                &e.aliases,
                true,
            )
        });
        let id_map: BTreeMap<&str, usize> = node_pairs
            .iter()
            .filter_map(|&(ei, pi)| topo.nodes.get(pi).map(|p| (p.id.as_str(), ei)))
            .collect();
        let (edges, direction_warnings) = score_edges(topo, expected, &id_map);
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
        VisionBenchmarkReport {
            case_id: expected.case_id.clone(),
            overall_f1: (containers.f1 + nodes.f1 + edges.f1) / 3.0,
            containers,
            nodes,
            edges,
            isolated_node_count,
            direction_warnings,
        }
    }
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

fn score_edges(
    topo: &Topology,
    expected: &VisionGroundTruth,
    id_map: &BTreeMap<&str, usize>,
) -> (PrecisionRecallF1, Vec<String>) {
    let epairs: Vec<_> = expected
        .edges
        .iter()
        .map(|e| {
            (
                resolve_exp(&expected.nodes, &e.source_label_or_slug),
                resolve_exp(&expected.nodes, &e.target_label_or_slug),
            )
        })
        .collect();
    let (mut used, mut matched) = (vec![false; epairs.len()], 0usize);
    let ends = |f: &str, t: &str| id_map.get(f).copied().zip(id_map.get(t).copied());
    let by_id: BTreeMap<&str, &Node> = topo.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let (mut warns, mut seen) = (Vec::new(), BTreeSet::new());
    let mut push = |m: String| {
        if seen.insert(m.clone()) {
            warns.push(m);
        }
    };

    for e in &topo.edges {
        let mut hit = None;
        if e.direction != EdgeDirection::None {
            if let Some((u, v)) = ends(&e.from, &e.to) {
                hit = epairs
                    .iter()
                    .enumerate()
                    .position(|(i, &(a, b))| !used[i] && a == Some(u) && b == Some(v));
            }
        }
        if let Some(ei) = hit {
            used[ei] = true;
            matched += 1;
        } else if e.direction == EdgeDirection::OneWay
            && ends(&e.from, &e.to).is_some_and(|(u, v)| epairs.contains(&(Some(v), Some(u))))
        {
            let fl = by_id
                .get(e.from.as_str())
                .map_or(e.from.as_str(), |n| n.label.as_str());
            let tl = by_id
                .get(e.to.as_str())
                .map_or(e.to.as_str(), |n| n.label.as_str());
            push(format!(
                "reversed edge '{}': predicted '{}' -> '{}', expected '{}' -> '{}'",
                e.id, fl, tl, tl, fl
            ));
        }
        if e.direction == EdgeDirection::OneWay {
            if let (Some(&fn_), Some(&tn)) = (by_id.get(e.from.as_str()), by_id.get(e.to.as_str()))
            {
                let passive = fn_.kind == NodeKind::Database || has_role_key(fn_, "dynamodb s3 rds aurora neptune elasticache redshift efs config cloudwatch cloudtrail cur");
                let compute = has_role_key(tn, "appsync api-gateway fargate ecs eks lambda ec2 alb nlb elb cloudfront waf step-functions codebuild");
                if passive && compute {
                    push(format!("suspicious edge direction '{}': passive/audit node '{}' ('{}') originates edge toward compute/API node '{}' ('{}')", e.id, fn_.id, fn_.label, tn.id, tn.label));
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
        "elastic container registry image=ecr-image|container image=ecr-image|ecr image=ecr-image|users=users|user=users"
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

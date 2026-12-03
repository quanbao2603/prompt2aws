//! Versioned AWS Well-Architected + Security/Cost Guardrail rule catalog (18 deterministic rules).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, Container, ContainerKind,
    Node,
};
use p2a_security::Redactor;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::model::{
    ArchitectureFinding, ArchitectureReviewReport, Confidence, FindingEvidence, FindingSeverity,
    FindingStatus, PolicyWaiver, RemediationStep, ReviewOptions, ReviewSummary, RuleDefinition,
    WellArchitectedPillar,
};

pub const ENGINE_VERSION: &str = "p2a-well-architected/1";
pub const RULESET_VERSION: &str = "aws-wa-guardrails/1.0";

/// Returns the deterministic, versioned catalog of all 18 AWS Well-Architected & Guardrail rules.
pub fn builtin_rule_catalog() -> Vec<RuleDefinition> {
    vec![
        RuleDefinition {
            rule_id: "SEC-S3-PUBLIC-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Security,
            default_severity: FindingSeverity::High,
            title: "S3 bucket public access block must be enabled".to_string(),
            description: "Amazon S3 buckets should explicitly enable Block Public Access and avoid wildcard bucket policies.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "SEC-IAM-WILDCARD-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Security,
            default_severity: FindingSeverity::High,
            title: "IAM policy must avoid wildcard (*) actions or resources".to_string(),
            description: "IAM roles and policies should enforce least privilege rather than '*' actions/resources.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "SEC-SG-PUBLIC-INGRESS-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Security,
            default_severity: FindingSeverity::High,
            title: "Security group should not expose sensitive ports to 0.0.0.0/0".to_string(),
            description: "SSH (22), RDP (3389), and database ports must not allow unrestricted public internet ingress.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "SEC-ENCRYPTION-MISSING-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Security,
            default_severity: FindingSeverity::High,
            title: "Stateful storage and databases must enable encryption at rest".to_string(),
            description: "RDS, DynamoDB, S3, SQS, and EFS resources should specify KMS or managed encryption at rest.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "SEC-SECRETS-EXPOSURE-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Security,
            default_severity: FindingSeverity::Critical,
            title: "Plaintext secrets or credentials detected in architecture metadata".to_string(),
            description: "Architecture documents must never embed AWS access keys, bearer tokens, private keys, or plaintext passwords.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "SEC-TLS-MISSING-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Security,
            default_severity: FindingSeverity::Medium,
            title: "Public entry points should enforce TLS/HTTPS in transit".to_string(),
            description: "ALB, CloudFront, and API Gateway entry points should enforce HTTPS/TLS 1.2+.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "SEC-PUBLIC-DATABASE-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Security,
            default_severity: FindingSeverity::Critical,
            title: "Database must not be placed in a public subnet or exposed publicly".to_string(),
            description: "RDS, Aurora, and ElastiCache workloads must reside in private isolated subnets.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "REL-MULTI-AZ-MISSING-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Reliability,
            default_severity: FindingSeverity::High,
            title: "Production databases should enable Multi-AZ failover".to_string(),
            description: "Relational databases serving production traffic should configure multi_az = true.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "REL-BACKUP-MISSING-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Reliability,
            default_severity: FindingSeverity::Medium,
            title: "Stateful databases should define automated backup retention".to_string(),
            description: "Configure backup_retention_period >= 7 days or DynamoDB PITR for recovery.".to_string(),
            guardrail: false,
        },
        RuleDefinition {
            rule_id: "REL-NAT-SINGLE-AZ-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Reliability,
            default_severity: FindingSeverity::Medium,
            title: "Single NAT Gateway creates a single-AZ egress point of failure".to_string(),
            description: "Multi-AZ private subnets relying on a single NAT Gateway lose outbound internet if that AZ fails.".to_string(),
            guardrail: false,
        },
        RuleDefinition {
            rule_id: "REL-SINGLE-INSTANCE-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Reliability,
            default_severity: FindingSeverity::Medium,
            title: "Compute workloads should avoid single-instance SPOFs".to_string(),
            description: "EC2 or ECS compute tiers should specify desired_count >= 2 or Auto Scaling Group protection.".to_string(),
            guardrail: false,
        },
        RuleDefinition {
            rule_id: "COST-NAT-GATEWAY-COUNT-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::CostOptimization,
            default_severity: FindingSeverity::Medium,
            title: "Review NAT Gateway count and VPC Gateway Endpoints".to_string(),
            description: "Multiple NAT Gateways incur hourly + per-GB processing charges; add S3/DynamoDB VPC Endpoints to reduce egress cost.".to_string(),
            guardrail: false,
        },
        RuleDefinition {
            rule_id: "COST-IDLE-RESOURCE-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::CostOptimization,
            default_severity: FindingSeverity::Low,
            title: "Disconnected or isolated AWS resources may incur idle cost".to_string(),
            description: "Resources with zero inbound/outbound architecture edges should be verified for active usage.".to_string(),
            guardrail: false,
        },
        RuleDefinition {
            rule_id: "COST-BUDGET-EXCEEDED-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::CostOptimization,
            default_severity: FindingSeverity::High,
            title: "Estimated monthly AWS cost exceeds configured budget ceiling".to_string(),
            description: "Architecture estimated monthly spend exceeds the team's monthly budget guardrail.".to_string(),
            guardrail: true,
        },
        RuleDefinition {
            rule_id: "COST-UNKNOWN-PRICING-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::CostOptimization,
            default_severity: FindingSeverity::Unknown,
            title: "Some resources have unknown pricing (never assumed as $0)".to_string(),
            description: "Resources missing pricing catalog coverage must be reported as unknown rather than zero cost.".to_string(),
            guardrail: false,
        },
        RuleDefinition {
            rule_id: "OPS-AUDIT-LOGGING-MISSING-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::OperationalExcellence,
            default_severity: FindingSeverity::Medium,
            title: "Workload should include centralized CloudWatch/CloudTrail audit logging".to_string(),
            description: "Include CloudWatch Logs or CloudTrail observability for operational troubleshooting and audit trails.".to_string(),
            guardrail: false,
        },
        RuleDefinition {
            rule_id: "PERF-BOTTLENECK-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::PerformanceEfficiency,
            default_severity: FindingSeverity::Medium,
            title: "High fan-in synchronous bottleneck without caching or queue decoupling".to_string(),
            description: "Nodes receiving >= 4 synchronous inbound edges without CloudFront/ElastiCache/SQS decoupling risk latency spikes.".to_string(),
            guardrail: false,
        },
        RuleDefinition {
            rule_id: "SUS-DATA-TRANSFER-001".to_string(),
            version: "1.0".to_string(),
            pillar: WellArchitectedPillar::Sustainability,
            default_severity: FindingSeverity::Low,
            title: "Consider edge caching (CloudFront) or serverless scaling to reduce redundant transfer/idle compute".to_string(),
            description: "Public web/API entry points serving static or read-heavy traffic benefit from CloudFront edge caching.".to_string(),
            guardrail: false,
        },
    ]
}

/// Deterministic SHA-256 hash of the built-in rule catalog for artifact provenance.
pub fn ruleset_hash() -> String {
    let catalog = builtin_rule_catalog();
    let payload = serde_json::to_string(&catalog).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(RULESET_VERSION.as_bytes());
    hasher.update(b":");
    hasher.update(payload.as_bytes());
    format!("sha256:{}", hex::encode(hasher.finalize()))
}

fn node_slug(node: &Node) -> String {
    node.catalog_ref
        .as_ref()
        .map(|c| c.slug.to_ascii_lowercase())
        .unwrap_or_else(|| node.label.to_ascii_lowercase())
}

fn is_s3(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("simple-storage-service") || s == "s3" || s.contains("s3-bucket")
}

fn is_iam(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("identity-and-access-management") || s == "iam" || s.contains("iam-role")
}

fn is_rds_or_db(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("rds")
        || s.contains("aurora")
        || s.contains("dynamodb")
        || s.contains("elasticache")
        || s.contains("redshift")
        || matches!(node.kind, p2a_schema::NodeKind::Database)
}

fn is_relational_db(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("rds") || s.contains("aurora")
}

fn is_stateful_storage_or_db(node: &Node) -> bool {
    let s = node_slug(node);
    is_rds_or_db(node) || is_s3(node) || s.contains("efs") || s.contains("sqs")
}

fn is_public_entry(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("load-balancing")
        || s.contains("alb")
        || s.contains("api-gateway")
        || s.contains("cloudfront")
}

fn is_nat(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("nat-gateway") || s.contains("nat_gateway")
}

fn is_compute_node(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("ec2") || s.contains("elastic-container-service") || s.contains("ecs")
}

fn is_logging_node(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("cloudwatch") || s.contains("cloudtrail") || s.contains("opensearch")
}

fn is_cache_or_queue(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("elasticache")
        || s.contains("cloudfront")
        || s.contains("sqs")
        || s.contains("eventbridge")
        || s.contains("sns")
}

fn meta_bool(map: &BTreeMap<String, Value>, keys: &[&str]) -> Option<bool> {
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
            if let Some(s) = v.as_str() {
                if s.eq_ignore_ascii_case("true") {
                    return Some(true);
                }
                if s.eq_ignore_ascii_case("false") {
                    return Some(false);
                }
            }
        }
    }
    None
}

fn meta_u64(map: &BTreeMap<String, Value>, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(n) = v.as_u64() {
                return Some(n);
            }
            if let Some(s) = v.as_str() {
                if let Ok(n) = s.parse::<u64>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn meta_str<'a>(map: &'a BTreeMap<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(v) = map.get(*k).and_then(Value::as_str) {
            return Some(v);
        }
    }
    None
}

fn container_ancestors_public(
    parent_id: Option<&str>,
    containers: &BTreeMap<&str, &Container>,
) -> bool {
    let mut cur = parent_id;
    let mut depth = 0usize;
    while let Some(pid) = cur {
        if depth > 32 {
            break;
        }
        depth += 1;
        if let Some(c) = containers.get(pid) {
            if matches!(
                c.kind,
                ContainerKind::PublicSubnet | ContainerKind::ExternalZone
            ) {
                return true;
            }
            cur = c.parent.as_deref();
        } else {
            break;
        }
    }
    false
}

fn make_finding_id(rule_id: &str, affected_ids: &[String]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(rule_id.as_bytes());
    hasher.update(b"|");
    let mut sorted = affected_ids.to_vec();
    sorted.sort();
    for id in &sorted {
        hasher.update(id.as_bytes());
        hasher.update(b",");
    }
    let hex_full = hex::encode(hasher.finalize());
    format!(
        "fnd_{}_{}",
        rule_id.to_ascii_lowercase().replace('-', "_"),
        &hex_full[..8]
    )
}

/// Evaluates all 18 AWS Well-Architected & Guardrails rules deterministically on a canonical document.
pub fn evaluate_document(
    doc: &ArchitectureDocument,
    options: &ReviewOptions,
) -> Result<ArchitectureReviewReport, String> {
    let canonical = canonicalize_document(doc);
    let topo_fp = fingerprint_topology(&canonical).map_err(|e| e.to_string())?;
    let rhash = ruleset_hash();

    let mut findings: Vec<ArchitectureFinding> = Vec::new();
    let mut triggered_rules: BTreeSet<String> = BTreeSet::new();

    // Collect global views across pages
    let mut all_nodes: Vec<(&str, &Node)> = Vec::new();
    let mut all_containers: Vec<(&str, &Container)> = Vec::new();
    let mut container_maps: BTreeMap<&str, BTreeMap<&str, &Container>> = BTreeMap::new();
    for page in &canonical.pages {
        let mut cmap = BTreeMap::new();
        for c in &page.topology.containers {
            cmap.insert(c.id.as_str(), c);
            all_containers.push((page.id.as_str(), c));
        }
        container_maps.insert(page.id.as_str(), cmap);
        for n in &page.topology.nodes {
            all_nodes.push((page.id.as_str(), n));
        }
    }

    // 1. SEC-SECRETS-EXPOSURE-001 — scan labels, subtitles, metadata, custom_data via Redactor
    let redactor = Redactor::new();
    let mut secret_hits: Vec<(String, String)> = Vec::new();
    for (_, n) in &all_nodes {
        let blob = serde_json::json!({
            "label": n.label,
            "subtitle": n.subtitle,
            "metadata": n.metadata,
            "custom_data": n.custom_data,
        })
        .to_string();
        let (_, rep) = redactor.redact_text(&blob);
        if rep.redacted_count > 0 {
            secret_hits.push((
                n.id.clone(),
                format!("{} secret pattern(s) matched", rep.redacted_count),
            ));
        }
    }
    if !secret_hits.is_empty() {
        triggered_rules.insert("SEC-SECRETS-EXPOSURE-001".to_string());
        let affected: Vec<String> = secret_hits.iter().map(|(id, _)| id.clone()).collect();
        findings.push(ArchitectureFinding {
            finding_id: make_finding_id("SEC-SECRETS-EXPOSURE-001", &affected),
            rule_id: "SEC-SECRETS-EXPOSURE-001".to_string(),
            pillar: WellArchitectedPillar::Security,
            severity: FindingSeverity::Critical,
            status: FindingStatus::Open,
            affected_ids: affected,
            title: "Plaintext secret or credential pattern found in node metadata".to_string(),
            rationale: "Embedding credentials in architecture YAML risks accidental leakage to Git, AI prompts, and exported diagrams.".to_string(),
            evidence: secret_hits
                .into_iter()
                .map(|(id, obs)| FindingEvidence {
                    element_id: id,
                    field: "metadata/label".to_string(),
                    observed: obs,
                    expected: "0 plaintext secret patterns; reference AWS Secrets Manager / SSM Parameter Store".to_string(),
                })
                .collect(),
            remediation: vec![RemediationStep {
                step: "Remove plaintext credentials and reference AWS Secrets Manager or KMS-encrypted SSM parameters.".to_string(),
                target_id: None,
                iac_hint: Some("Use aws_secretsmanager_secret or manage_master_user_password = true".to_string()),
            }],
            confidence: Confidence::High,
            source_fingerprint: topo_fp.clone(),
            rule_version: "1.0".to_string(),
            active_waiver_id: None,
            waiver_note: None,
        });
    }

    // 2. SEC-S3-PUBLIC-001 — S3 public_access_block check (missing metadata => Unknown!)
    for (_, n) in all_nodes.iter().filter(|(_, n)| is_s3(n)) {
        triggered_rules.insert("SEC-S3-PUBLIC-001".to_string());
        match meta_bool(&n.metadata, &["public_access_block", "block_public_access"]) {
            Some(true) => {}
            Some(false) => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("SEC-S3-PUBLIC-001", &affected),
                    rule_id: "SEC-S3-PUBLIC-001".to_string(),
                    pillar: WellArchitectedPillar::Security,
                    severity: FindingSeverity::High,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: format!("S3 bucket '{}' disables Block Public Access", n.label),
                    rationale: "Publicly readable or writable S3 buckets are a leading cause of cloud data exposure.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: n.id.clone(),
                        field: "metadata.public_access_block".to_string(),
                        observed: "false".to_string(),
                        expected: "true".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Set public_access_block = true and serve web assets via CloudFront OAC instead.".to_string(),
                        target_id: Some(n.id.clone()),
                        iac_hint: Some("aws_s3_bucket_public_access_block with all 4 block flags = true".to_string()),
                    }],
                    confidence: Confidence::High,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
            None => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("SEC-S3-PUBLIC-001", &affected),
                    rule_id: "SEC-S3-PUBLIC-001".to_string(),
                    pillar: WellArchitectedPillar::Security,
                    severity: FindingSeverity::Unknown,
                    status: FindingStatus::Unknown,
                    affected_ids: affected,
                    title: format!("S3 bucket '{}' public access posture is unknown", n.label),
                    rationale: "Missing public_access_block metadata is never treated as pass; verify bucket policy and Block Public Access.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: n.id.clone(),
                        field: "metadata.public_access_block".to_string(),
                        observed: "<missing>".to_string(),
                        expected: "true".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Explicitly record public_access_block: true in metadata or import Terraform/AWS bucket configuration.".to_string(),
                        target_id: Some(n.id.clone()),
                        iac_hint: Some("Add aws_s3_bucket_public_access_block".to_string()),
                    }],
                    confidence: Confidence::Low,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }
    }

    // 3. SEC-IAM-WILDCARD-001 — IAM wildcard policy check (missing policy => Unknown!)
    for (_, n) in all_nodes.iter().filter(|(_, n)| is_iam(n)) {
        triggered_rules.insert("SEC-IAM-WILDCARD-001".to_string());
        let policy_raw = n
            .metadata
            .get("policy")
            .or_else(|| n.metadata.get("actions"));
        match policy_raw {
            Some(val) => {
                let s = val.to_string();
                if s.contains("\"*\"") || s.contains(":*") {
                    let affected = vec![n.id.clone()];
                    findings.push(ArchitectureFinding {
                        finding_id: make_finding_id("SEC-IAM-WILDCARD-001", &affected),
                        rule_id: "SEC-IAM-WILDCARD-001".to_string(),
                        pillar: WellArchitectedPillar::Security,
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        affected_ids: affected,
                        title: format!("IAM entity '{}' contains wildcard privileges", n.label),
                        rationale: "Wildcard IAM actions or resources violate AWS least-privilege security principles.".to_string(),
                        evidence: vec![FindingEvidence {
                            element_id: n.id.clone(),
                            field: "metadata.policy".to_string(),
                            observed: "contains '*' wildcard".to_string(),
                            expected: "scoped service actions and specific ARNs".to_string(),
                        }],
                        remediation: vec![RemediationStep {
                            step: "Replace wildcard actions/resources with explicit least-privilege ARNs.".to_string(),
                            target_id: Some(n.id.clone()),
                            iac_hint: Some("Use aws_iam_policy_document with scoped actions & resources".to_string()),
                        }],
                        confidence: Confidence::High,
                        source_fingerprint: topo_fp.clone(),
                        rule_version: "1.0".to_string(),
                        active_waiver_id: None,
                        waiver_note: None,
                    });
                }
            }
            None => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("SEC-IAM-WILDCARD-001", &affected),
                    rule_id: "SEC-IAM-WILDCARD-001".to_string(),
                    pillar: WellArchitectedPillar::Security,
                    severity: FindingSeverity::Unknown,
                    status: FindingStatus::Unknown,
                    affected_ids: affected,
                    title: format!("IAM policy scope for '{}' is unknown", n.label),
                    rationale: "IAM node lacks policy metadata; cannot confirm least privilege.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: n.id.clone(),
                        field: "metadata.policy".to_string(),
                        observed: "<missing>".to_string(),
                        expected: "explicit policy actions/resources".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Attach least-privilege policy metadata or import IAM policy from Terraform/AWS.".to_string(),
                        target_id: Some(n.id.clone()),
                        iac_hint: None,
                    }],
                    confidence: Confidence::Low,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }
    }

    // 4. SEC-SG-PUBLIC-INGRESS-001 — SecurityGroup containers or node ingress_cidr metadata
    for (_, c) in all_containers
        .iter()
        .filter(|(_, c)| matches!(c.kind, ContainerKind::SecurityGroup))
    {
        triggered_rules.insert("SEC-SG-PUBLIC-INGRESS-001".to_string());
        let cidr = meta_str(&c.metadata, &["ingress_cidr", "cidr_blocks"]);
        let port = meta_u64(&c.metadata, &["ingress_port", "from_port"]);
        match cidr {
            Some(v) if v.contains("0.0.0.0/0") || v.contains("::/0") => {
                let sensitive =
                    matches!(port, Some(22 | 3389 | 3306 | 5432 | 6379 | 27017)) || port.is_none();
                if sensitive {
                    let affected = vec![c.id.clone()];
                    findings.push(ArchitectureFinding {
                        finding_id: make_finding_id("SEC-SG-PUBLIC-INGRESS-001", &affected),
                        rule_id: "SEC-SG-PUBLIC-INGRESS-001".to_string(),
                        pillar: WellArchitectedPillar::Security,
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        affected_ids: affected,
                        title: format!("Security group '{}' allows 0.0.0.0/0 public ingress", c.label),
                        rationale: "Unrestricted public ingress exposes management or data ports directly to internet scanners.".to_string(),
                        evidence: vec![FindingEvidence {
                            element_id: c.id.clone(),
                            field: "metadata.ingress_cidr".to_string(),
                            observed: format!("{v} (port={port:?})"),
                            expected: "restricted VPC CIDR or upstream security group ID".to_string(),
                        }],
                        remediation: vec![RemediationStep {
                            step: "Restrict ingress to internal VPC CIDRs or use AWS Systems Manager Session Manager instead of SSH.".to_string(),
                            target_id: Some(c.id.clone()),
                            iac_hint: Some("Replace cidr_blocks = [\"0.0.0.0/0\"] with security_groups = [aws_security_group.alb.id]".to_string()),
                        }],
                        confidence: Confidence::High,
                        source_fingerprint: topo_fp.clone(),
                        rule_version: "1.0".to_string(),
                        active_waiver_id: None,
                        waiver_note: None,
                    });
                }
            }
            Some(_) => {}
            None => {
                let affected = vec![c.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("SEC-SG-PUBLIC-INGRESS-001", &affected),
                    rule_id: "SEC-SG-PUBLIC-INGRESS-001".to_string(),
                    pillar: WellArchitectedPillar::Security,
                    severity: FindingSeverity::Unknown,
                    status: FindingStatus::Unknown,
                    affected_ids: affected,
                    title: format!("Security group '{}' ingress rules are unknown", c.label),
                    rationale: "Security group lacks ingress_cidr metadata; cannot verify public exposure.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: c.id.clone(),
                        field: "metadata.ingress_cidr".to_string(),
                        observed: "<missing>".to_string(),
                        expected: "explicit ingress CIDR / port rules".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Populate ingress_cidr/ingress_port metadata or import aws_security_group rules.".to_string(),
                        target_id: Some(c.id.clone()),
                        iac_hint: None,
                    }],
                    confidence: Confidence::Low,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }
    }

    // 5. SEC-PUBLIC-DATABASE-001 — Databases inside public subnets or marked publicly_accessible=true
    for (page_id, n) in all_nodes.iter().filter(|(_, n)| is_rds_or_db(n)) {
        let cmap = container_maps.get(*page_id);
        let in_public = cmap.is_some_and(|m| container_ancestors_public(n.parent.as_deref(), m));
        let explicit_public = meta_bool(&n.metadata, &["publicly_accessible"]).unwrap_or(false);
        if in_public || explicit_public {
            triggered_rules.insert("SEC-PUBLIC-DATABASE-001".to_string());
            let affected = vec![n.id.clone()];
            findings.push(ArchitectureFinding {
                finding_id: make_finding_id("SEC-PUBLIC-DATABASE-001", &affected),
                rule_id: "SEC-PUBLIC-DATABASE-001".to_string(),
                pillar: WellArchitectedPillar::Security,
                severity: FindingSeverity::Critical,
                status: FindingStatus::Open,
                affected_ids: affected,
                title: format!("Database '{}' is placed in a public subnet or publicly accessible", n.label),
                rationale: "Exposing databases directly to public subnets creates severe unauthorized access risk.".to_string(),
                evidence: vec![FindingEvidence {
                    element_id: n.id.clone(),
                    field: "parent / metadata.publicly_accessible".to_string(),
                    observed: format!("in_public_subnet={in_public}, publicly_accessible={explicit_public}"),
                    expected: "private_subnet and publicly_accessible=false".to_string(),
                }],
                remediation: vec![RemediationStep {
                    step: "Move database into a private_subnet container and set publicly_accessible = false.".to_string(),
                    target_id: Some(n.id.clone()),
                    iac_hint: Some("publicly_accessible = false; db_subnet_group_name = private subnets".to_string()),
                }],
                confidence: Confidence::High,
                source_fingerprint: topo_fp.clone(),
                rule_version: "1.0".to_string(),
                active_waiver_id: None,
                waiver_note: None,
            });
        }
    }

    // 6. SEC-ENCRYPTION-MISSING-001 — Stateful storage/DB encryption at rest (missing => Unknown!)
    for (_, n) in all_nodes
        .iter()
        .filter(|(_, n)| is_stateful_storage_or_db(n))
    {
        triggered_rules.insert("SEC-ENCRYPTION-MISSING-001".to_string());
        match meta_bool(
            &n.metadata,
            &["encrypted", "storage_encrypted", "kms_encrypted"],
        ) {
            Some(true) => {}
            Some(false) => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("SEC-ENCRYPTION-MISSING-001", &affected),
                    rule_id: "SEC-ENCRYPTION-MISSING-001".to_string(),
                    pillar: WellArchitectedPillar::Security,
                    severity: FindingSeverity::High,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: format!(
                        "Stateful resource '{}' disables encryption at rest",
                        n.label
                    ),
                    rationale: "Unencrypted data stores violate security and compliance baselines."
                        .to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: n.id.clone(),
                        field: "metadata.storage_encrypted".to_string(),
                        observed: "false".to_string(),
                        expected: "true (KMS CMK or AWS-managed key)".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Enable storage_encrypted = true with a KMS key.".to_string(),
                        target_id: Some(n.id.clone()),
                        iac_hint: Some("storage_encrypted = true".to_string()),
                    }],
                    confidence: Confidence::High,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
            None => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("SEC-ENCRYPTION-MISSING-001", &affected),
                    rule_id: "SEC-ENCRYPTION-MISSING-001".to_string(),
                    pillar: WellArchitectedPillar::Security,
                    severity: FindingSeverity::Unknown,
                    status: FindingStatus::Unknown,
                    affected_ids: affected,
                    title: format!("Encryption at rest for '{}' is unspecified", n.label),
                    rationale:
                        "Missing encryption metadata is marked unknown rather than passed silently."
                            .to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: n.id.clone(),
                        field: "metadata.storage_encrypted".to_string(),
                        observed: "<missing>".to_string(),
                        expected: "true".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Document encrypted: true / kms_key_id in node metadata.".to_string(),
                        target_id: Some(n.id.clone()),
                        iac_hint: Some("storage_encrypted = true".to_string()),
                    }],
                    confidence: Confidence::Low,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }
    }

    // 7. SEC-TLS-MISSING-001 — Public entry points TLS/HTTPS check
    for (_, n) in all_nodes.iter().filter(|(_, n)| is_public_entry(n)) {
        triggered_rules.insert("SEC-TLS-MISSING-001".to_string());
        if meta_bool(&n.metadata, &["tls_enabled", "https_only"]) == Some(false) {
            let affected = vec![n.id.clone()];
            findings.push(ArchitectureFinding {
                finding_id: make_finding_id("SEC-TLS-MISSING-001", &affected),
                rule_id: "SEC-TLS-MISSING-001".to_string(),
                pillar: WellArchitectedPillar::Security,
                severity: FindingSeverity::Medium,
                status: FindingStatus::Open,
                affected_ids: affected,
                title: format!("Public entry point '{}' does not enforce HTTPS/TLS", n.label),
                rationale: "Serving unencrypted HTTP traffic exposes session tokens and payloads in transit.".to_string(),
                evidence: vec![FindingEvidence {
                    element_id: n.id.clone(),
                    field: "metadata.https_only".to_string(),
                    observed: "false".to_string(),
                    expected: "true (ACM TLS 1.2+)".to_string(),
                }],
                remediation: vec![RemediationStep {
                    step: "Enable HTTPS listener with AWS Certificate Manager and redirect HTTP -> HTTPS.".to_string(),
                    target_id: Some(n.id.clone()),
                    iac_hint: Some("viewer_protocol_policy = \"redirect-to-https\"".to_string()),
                }],
                confidence: Confidence::High,
                source_fingerprint: topo_fp.clone(),
                rule_version: "1.0".to_string(),
                active_waiver_id: None,
                waiver_note: None,
            });
        }
    }

    // 8. REL-MULTI-AZ-MISSING-001 & 9. REL-BACKUP-MISSING-001
    for (_, n) in all_nodes.iter().filter(|(_, n)| is_relational_db(n)) {
        triggered_rules.insert("REL-MULTI-AZ-MISSING-001".to_string());
        match meta_bool(&n.metadata, &["multi_az"]) {
            Some(true) => {}
            Some(false) => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("REL-MULTI-AZ-MISSING-001", &affected),
                    rule_id: "REL-MULTI-AZ-MISSING-001".to_string(),
                    pillar: WellArchitectedPillar::Reliability,
                    severity: FindingSeverity::High,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: format!("Relational database '{}' runs in Single-AZ mode", n.label),
                    rationale: "Single-AZ RDS instances experience extended downtime during AZ failures or maintenance.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: n.id.clone(),
                        field: "metadata.multi_az".to_string(),
                        observed: "false".to_string(),
                        expected: "true".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Enable Multi-AZ deployment across at least two private subnets.".to_string(),
                        target_id: Some(n.id.clone()),
                        iac_hint: Some("multi_az = true".to_string()),
                    }],
                    confidence: Confidence::High,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
            None => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("REL-MULTI-AZ-MISSING-001", &affected),
                    rule_id: "REL-MULTI-AZ-MISSING-001".to_string(),
                    pillar: WellArchitectedPillar::Reliability,
                    severity: FindingSeverity::Unknown,
                    status: FindingStatus::Unknown,
                    affected_ids: affected,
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
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }

        triggered_rules.insert("REL-BACKUP-MISSING-001".to_string());
        match meta_u64(
            &n.metadata,
            &["backup_retention_days", "backup_retention_period"],
        ) {
            Some(days) if days >= 7 => {}
            Some(days) => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("REL-BACKUP-MISSING-001", &affected),
                    rule_id: "REL-BACKUP-MISSING-001".to_string(),
                    pillar: WellArchitectedPillar::Reliability,
                    severity: FindingSeverity::Medium,
                    status: FindingStatus::Open,
                    affected_ids: affected,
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
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
            None => {
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("REL-BACKUP-MISSING-001", &affected),
                    rule_id: "REL-BACKUP-MISSING-001".to_string(),
                    pillar: WellArchitectedPillar::Reliability,
                    severity: FindingSeverity::Unknown,
                    status: FindingStatus::Unknown,
                    affected_ids: affected,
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
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }
    }

    // 10. REL-NAT-SINGLE-AZ-001 & 12. COST-NAT-GATEWAY-COUNT-001
    let nat_nodes: Vec<&Node> = all_nodes
        .iter()
        .filter(|(_, n)| is_nat(n))
        .map(|(_, n)| *n)
        .collect();
    let az_count = all_containers
        .iter()
        .filter(|(_, c)| matches!(c.kind, ContainerKind::AvailabilityZone))
        .count();
    if nat_nodes.len() == 1 && az_count >= 2 {
        triggered_rules.insert("REL-NAT-SINGLE-AZ-001".to_string());
        let affected = vec![nat_nodes[0].id.clone()];
        findings.push(ArchitectureFinding {
            finding_id: make_finding_id("REL-NAT-SINGLE-AZ-001", &affected),
            rule_id: "REL-NAT-SINGLE-AZ-001".to_string(),
            pillar: WellArchitectedPillar::Reliability,
            severity: FindingSeverity::Medium,
            status: FindingStatus::Open,
            affected_ids: affected,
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
            source_fingerprint: topo_fp.clone(),
            rule_version: "1.0".to_string(),
            active_waiver_id: None,
            waiver_note: None,
        });
    }
    if nat_nodes.len() >= 2 {
        triggered_rules.insert("COST-NAT-GATEWAY-COUNT-001".to_string());
        let affected: Vec<String> = nat_nodes.iter().map(|n| n.id.clone()).collect();
        findings.push(ArchitectureFinding {
            finding_id: make_finding_id("COST-NAT-GATEWAY-COUNT-001", &affected),
            rule_id: "COST-NAT-GATEWAY-COUNT-001".to_string(),
            pillar: WellArchitectedPillar::CostOptimization,
            severity: FindingSeverity::Medium,
            status: FindingStatus::Open,
            affected_ids: affected,
            title: format!("{} NAT Gateways detected — verify VPC Gateway Endpoints", nat_nodes.len()),
            rationale: "NAT Gateways charge hourly + per-GB processed; S3/DynamoDB Gateway Endpoints eliminate NAT processing fees for AWS traffic.".to_string(),
            evidence: vec![FindingEvidence {
                element_id: nat_nodes[0].id.clone(),
                field: "nat_gateway_count".to_string(),
                observed: format!("{} NAT Gateways", nat_nodes.len()),
                expected: "Pair with free S3/DynamoDB VPC Gateway Endpoints".to_string(),
            }],
            remediation: vec![RemediationStep {
                step: "Add S3 and DynamoDB VPC Gateway Endpoints to bypass NAT Gateway data processing charges.".to_string(),
                target_id: None,
                iac_hint: Some("aws_vpc_endpoint (vpc_endpoint_type = \"Gateway\")".to_string()),
            }],
            confidence: Confidence::Medium,
            source_fingerprint: topo_fp.clone(),
            rule_version: "1.0".to_string(),
            active_waiver_id: None,
            waiver_note: None,
        });
    }

    // 11. REL-SINGLE-INSTANCE-001
    for (_, n) in all_nodes.iter().filter(|(_, n)| is_compute_node(n)) {
        if let Some(count) = meta_u64(&n.metadata, &["desired_count", "instance_count"]) {
            if count <= 1 {
                triggered_rules.insert("REL-SINGLE-INSTANCE-001".to_string());
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("REL-SINGLE-INSTANCE-001", &affected),
                    rule_id: "REL-SINGLE-INSTANCE-001".to_string(),
                    pillar: WellArchitectedPillar::Reliability,
                    severity: FindingSeverity::Medium,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: format!("Compute workload '{}' has desired_count = {count}", n.label),
                    rationale: "Single compute instances are vulnerable to host or AZ outages."
                        .to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: n.id.clone(),
                        field: "metadata.desired_count".to_string(),
                        observed: count.to_string(),
                        expected: ">= 2 across multiple AZs".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Scale desired_count >= 2 across multiple subnets/AZs.".to_string(),
                        target_id: Some(n.id.clone()),
                        iac_hint: Some("desired_count = 2".to_string()),
                    }],
                    confidence: Confidence::High,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }
    }

    // 13. COST-IDLE-RESOURCE-001 & 17. PERF-BOTTLENECK-001
    for page in &canonical.pages {
        let mut inbound: BTreeMap<&str, usize> = BTreeMap::new();
        let mut degree: BTreeMap<&str, usize> = BTreeMap::new();
        for e in &page.topology.edges {
            *degree.entry(e.from.as_str()).or_insert(0) += 1;
            *degree.entry(e.to.as_str()).or_insert(0) += 1;
            *inbound.entry(e.to.as_str()).or_insert(0) += 1;
        }
        let has_decoupling = page.topology.nodes.iter().any(is_cache_or_queue);

        if page.topology.nodes.len() > 1 {
            let isolated: Vec<String> = page
                .topology
                .nodes
                .iter()
                .filter(|n| degree.get(n.id.as_str()).copied().unwrap_or(0) == 0)
                .map(|n| n.id.clone())
                .collect();
            if !isolated.is_empty() {
                triggered_rules.insert("COST-IDLE-RESOURCE-001".to_string());
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("COST-IDLE-RESOURCE-001", &isolated),
                    rule_id: "COST-IDLE-RESOURCE-001".to_string(),
                    pillar: WellArchitectedPillar::CostOptimization,
                    severity: FindingSeverity::Low,
                    status: FindingStatus::Open,
                    affected_ids: isolated.clone(),
                    title: format!(
                        "{} isolated node(s) have zero architecture edges",
                        isolated.len()
                    ),
                    rationale: "Unconnected resources may represent idle or orphaned cloud spend."
                        .to_string(),
                    evidence: isolated
                        .iter()
                        .map(|id| FindingEvidence {
                            element_id: id.clone(),
                            field: "topology.edges".to_string(),
                            observed: "degree = 0".to_string(),
                            expected: "connected via semantic edge or removed if unused"
                                .to_string(),
                        })
                        .collect(),
                    remediation: vec![RemediationStep {
                        step:
                            "Connect active services with edges or decommission unused resources."
                                .to_string(),
                        target_id: None,
                        iac_hint: None,
                    }],
                    confidence: Confidence::Medium,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }

        for n in &page.topology.nodes {
            let inc = inbound.get(n.id.as_str()).copied().unwrap_or(0);
            if inc >= 4 && !is_cache_or_queue(n) && !has_decoupling {
                triggered_rules.insert("PERF-BOTTLENECK-001".to_string());
                let affected = vec![n.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id("PERF-BOTTLENECK-001", &affected),
                    rule_id: "PERF-BOTTLENECK-001".to_string(),
                    pillar: WellArchitectedPillar::PerformanceEfficiency,
                    severity: FindingSeverity::Medium,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: format!("Node '{}' has high synchronous fan-in ({inc} edges)", n.label),
                    rationale: "High synchronous fan-in without caching or queue decoupling increases tail latency under burst load.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: n.id.clone(),
                        field: "inbound_edges".to_string(),
                        observed: format!("{inc} inbound edges; decoupling=false"),
                        expected: "ElastiCache/CloudFront caching or SQS/EventBridge decoupling".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Introduce Amazon ElastiCache for read caching or SQS/EventBridge for asynchronous fan-in.".to_string(),
                        target_id: Some(n.id.clone()),
                        iac_hint: None,
                    }],
                    confidence: Confidence::Medium,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: "1.0".to_string(),
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }
    }

    // 14. COST-BUDGET-EXCEEDED-001
    if let (Some(budget), Some(est)) = (options.monthly_budget_usd, options.estimated_monthly_usd) {
        if est > budget {
            triggered_rules.insert("COST-BUDGET-EXCEEDED-001".to_string());
            let affected = vec![canonical.meta.id.clone()];
            findings.push(ArchitectureFinding {
                finding_id: make_finding_id("COST-BUDGET-EXCEEDED-001", &affected),
                rule_id: "COST-BUDGET-EXCEEDED-001".to_string(),
                pillar: WellArchitectedPillar::CostOptimization,
                severity: FindingSeverity::High,
                status: FindingStatus::Open,
                affected_ids: affected,
                title: format!("Estimated monthly cost (${est:.2}) exceeds budget (${budget:.2})"),
                rationale: "Workload cost estimate breaches the configured monthly budget ceiling.".to_string(),
                evidence: vec![FindingEvidence {
                    element_id: canonical.meta.id.clone(),
                    field: "pricing.total_monthly_usd_est".to_string(),
                    observed: format!("${est:.2}/mo"),
                    expected: format!("<= ${budget:.2}/mo"),
                }],
                remediation: vec![RemediationStep {
                    step: "Right-size compute/database tiers, leverage Graviton/Spot, or adjust budget policy.".to_string(),
                    target_id: None,
                    iac_hint: None,
                }],
                confidence: Confidence::High,
                source_fingerprint: topo_fp.clone(),
                rule_version: "1.0".to_string(),
                active_waiver_id: None,
                waiver_note: None,
            });
        }
    }

    // 15. COST-UNKNOWN-PRICING-001
    if !options.unpriced_node_ids.is_empty() {
        triggered_rules.insert("COST-UNKNOWN-PRICING-001".to_string());
        let mut affected = options.unpriced_node_ids.clone();
        affected.sort();
        affected.dedup();
        findings.push(ArchitectureFinding {
            finding_id: make_finding_id("COST-UNKNOWN-PRICING-001", &affected),
            rule_id: "COST-UNKNOWN-PRICING-001".to_string(),
            pillar: WellArchitectedPillar::CostOptimization,
            severity: FindingSeverity::Unknown,
            status: FindingStatus::Unknown,
            affected_ids: affected.clone(),
            title: format!("{} resource(s) have unknown pricing coverage", affected.len()),
            rationale: "Unknown pricing is never assumed to be $0/mo; review pricing assumptions explicitly.".to_string(),
            evidence: affected
                .iter()
                .map(|id| FindingEvidence {
                    element_id: id.clone(),
                    field: "pricing.sku".to_string(),
                    observed: "<unpriced>".to_string(),
                    expected: "explicit pricing SKU or online AWS Price List quote".to_string(),
                })
                .collect(),
            remediation: vec![RemediationStep {
                step: "Attach node pricing SKU/usage_profile metadata or run online AWS Price List comparison.".to_string(),
                target_id: None,
                iac_hint: None,
            }],
            confidence: Confidence::Medium,
            source_fingerprint: topo_fp.clone(),
            rule_version: "1.0".to_string(),
            active_waiver_id: None,
            waiver_note: None,
        });
    }

    // 16. OPS-AUDIT-LOGGING-MISSING-001
    if !all_nodes.is_empty() && !all_nodes.iter().any(|(_, n)| is_logging_node(n)) {
        triggered_rules.insert("OPS-AUDIT-LOGGING-MISSING-001".to_string());
        let affected = vec![canonical.meta.id.clone()];
        findings.push(ArchitectureFinding {
            finding_id: make_finding_id("OPS-AUDIT-LOGGING-MISSING-001", &affected),
            rule_id: "OPS-AUDIT-LOGGING-MISSING-001".to_string(),
            pillar: WellArchitectedPillar::OperationalExcellence,
            severity: FindingSeverity::Medium,
            status: FindingStatus::Open,
            affected_ids: affected,
            title: "No centralized CloudWatch or CloudTrail audit logging node found".to_string(),
            rationale: "Centralized observability and API audit logging are core Operational Excellence controls.".to_string(),
            evidence: vec![FindingEvidence {
                element_id: canonical.meta.id.clone(),
                field: "topology.nodes".to_string(),
                observed: "0 CloudWatch/CloudTrail nodes".to_string(),
                expected: ">= 1 centralized observability/audit service".to_string(),
            }],
            remediation: vec![RemediationStep {
                step: "Add Amazon CloudWatch Logs and AWS CloudTrail for operational metrics and security audits.".to_string(),
                target_id: None,
                iac_hint: Some("aws_cloudwatch_log_group + aws_cloudtrail".to_string()),
            }],
            confidence: Confidence::Medium,
            source_fingerprint: topo_fp.clone(),
            rule_version: "1.0".to_string(),
            active_waiver_id: None,
            waiver_note: None,
        });
    }

    // 18. SUS-DATA-TRANSFER-001
    let has_public_entry = all_nodes.iter().any(|(_, n)| is_public_entry(n));
    let has_cloudfront = all_nodes
        .iter()
        .any(|(_, n)| node_slug(n).contains("cloudfront"));
    if has_public_entry && !has_cloudfront {
        triggered_rules.insert("SUS-DATA-TRANSFER-001".to_string());
        let affected: Vec<String> = all_nodes
            .iter()
            .filter(|(_, n)| is_public_entry(n))
            .map(|(_, n)| n.id.clone())
            .collect();
        findings.push(ArchitectureFinding {
            finding_id: make_finding_id("SUS-DATA-TRANSFER-001", &affected),
            rule_id: "SUS-DATA-TRANSFER-001".to_string(),
            pillar: WellArchitectedPillar::Sustainability,
            severity: FindingSeverity::Low,
            status: FindingStatus::Open,
            affected_ids: affected,
            title: "Public entry point lacks edge CDN caching (CloudFront)".to_string(),
            rationale: "Serving repeat read traffic directly from regional origins increases network transfer energy and egress cost.".to_string(),
            evidence: vec![FindingEvidence {
                element_id: canonical.meta.id.clone(),
                field: "topology.nodes".to_string(),
                observed: "public entry without CloudFront CDN".to_string(),
                expected: "Amazon CloudFront edge caching for cacheable workloads".to_string(),
            }],
            remediation: vec![RemediationStep {
                step: "Evaluate placing Amazon CloudFront in front of public ALB/API Gateway/S3 origins.".to_string(),
                target_id: None,
                iac_hint: Some("aws_cloudfront_distribution".to_string()),
            }],
            confidence: Confidence::Low,
            source_fingerprint: topo_fp.clone(),
            rule_version: "1.0".to_string(),
            active_waiver_id: None,
            waiver_note: None,
        });
    }

    // Optionally include explicit NotApplicable entries for rules that did not apply.
    if options.include_not_applicable {
        for rule in builtin_rule_catalog() {
            if !triggered_rules.contains(&rule.rule_id) {
                let affected = vec![canonical.meta.id.clone()];
                findings.push(ArchitectureFinding {
                    finding_id: make_finding_id(&rule.rule_id, &affected),
                    rule_id: rule.rule_id,
                    pillar: rule.pillar,
                    severity: FindingSeverity::Info,
                    status: FindingStatus::NotApplicable,
                    affected_ids: affected,
                    title: rule.title,
                    rationale: "Rule did not match applicable resources in this architecture."
                        .to_string(),
                    evidence: Vec::new(),
                    remediation: Vec::new(),
                    confidence: Confidence::High,
                    source_fingerprint: topo_fp.clone(),
                    rule_version: rule.version,
                    active_waiver_id: None,
                    waiver_note: None,
                });
            }
        }
    }

    // Apply policy waivers (active waivers mark `Waived`; expired waivers revert to `Open` without deletion!)
    let mut expired_waivers_count = 0usize;
    let waiver_map: BTreeMap<&str, &PolicyWaiver> = options
        .waivers
        .iter()
        .map(|w| (w.finding_id.as_str(), w))
        .collect();
    for f in &mut findings {
        if let Some(w) = waiver_map.get(f.finding_id.as_str()) {
            if options.now_epoch_secs <= w.expires_at_epoch_secs {
                f.status = FindingStatus::Waived;
                f.active_waiver_id = Some(w.waiver_id.clone());
                f.waiver_note = Some(format!(
                    "Waived by {} (owner: {}, reason: {}) until {}",
                    w.approved_by, w.owner, w.reason, w.expires_at_epoch_secs
                ));
            } else {
                expired_waivers_count += 1;
                if matches!(
                    f.status,
                    FindingStatus::Waived | FindingStatus::Acknowledged
                ) {
                    f.status = FindingStatus::Open;
                }
                f.active_waiver_id = None;
                f.waiver_note = Some(format!(
                    "Waiver '{}' expired at {}; finding returned to {}",
                    w.waiver_id,
                    w.expires_at_epoch_secs,
                    f.status.as_str()
                ));
            }
        }
    }

    // Deterministic sorting: severity (Critical -> Unknown), then rule_id, then finding_id
    findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.rule_id.cmp(&b.rule_id))
            .then_with(|| a.finding_id.cmp(&b.finding_id))
    });

    // Build summary
    let guardrail_ids: BTreeSet<String> = builtin_rule_catalog()
        .into_iter()
        .filter(|r| r.guardrail)
        .map(|r| r.rule_id)
        .collect();
    let mut summary = ReviewSummary {
        total_findings: findings.len(),
        expired_waivers_count,
        ..Default::default()
    };
    for f in &findings {
        match f.status {
            FindingStatus::Open => summary.open_count += 1,
            FindingStatus::Unknown => summary.unknown_count += 1,
            FindingStatus::Waived => summary.waived_count += 1,
            FindingStatus::NotApplicable => summary.not_applicable_count += 1,
            FindingStatus::Acknowledged | FindingStatus::Resolved => {}
        }
        *summary
            .by_severity
            .entry(f.severity.as_str().to_string())
            .or_insert(0) += 1;
        *summary
            .by_pillar
            .entry(f.pillar.as_str().to_string())
            .or_insert(0) += 1;

        if guardrail_ids.contains(&f.rule_id)
            && matches!(f.status, FindingStatus::Open)
            && matches!(
                f.severity,
                FindingSeverity::Critical | FindingSeverity::High
            )
        {
            summary.blocking_guardrails += 1;
        }
    }

    let guardrail_passed = if options.strict_guardrails {
        summary.blocking_guardrails == 0
    } else {
        !findings.iter().any(|f| {
            matches!(f.status, FindingStatus::Open)
                && matches!(f.severity, FindingSeverity::Critical)
        })
    };

    Ok(ArchitectureReviewReport {
        engine_version: ENGINE_VERSION.to_string(),
        ruleset_version: RULESET_VERSION.to_string(),
        ruleset_hash: rhash,
        document_id: canonical.meta.id,
        document_revision: canonical.document_revision,
        topology_fingerprint: topo_fp,
        strict_guardrails: options.strict_guardrails,
        guardrail_passed,
        summary,
        findings,
    })
}

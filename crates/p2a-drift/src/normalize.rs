//! Deterministic SourceGraph normalization with stable multi-source identity priority (§3.5).

use std::collections::BTreeMap;

use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};
use serde_json::Value;

use crate::error::DriftError;
use crate::model::{
    ArchitectureSourceKind, NormalizedRelation, NormalizedResource, SourceGraph, SourceProvenance,
};

/// Canonical semantic metadata keys tracked across diagram, IaC, and AWS sources.
pub const TRACKED_SEMANTIC_FIELDS: &[&str] = &[
    "storage_encrypted",
    "encrypted",
    "multi_az",
    "publicly_accessible",
    "public_access_block",
    "backup_retention_period",
    "ingress_cidr",
    "desired_count",
    "https_only",
    "guardrail_id",
    "guardrails_enabled",
    "invocation_logging_enabled",
    "logging_destination",
    "max_tokens_budget",
    "authorizer_type",
    "throttling_rate_limit",
    "throttling_burst_limit",
    "throttling_enabled",
    "origin_access_control",
    "oac_enabled",
    "oac_bucket_policy",
    "waf_web_acl_id",
    "waf_enabled",
    "az_count",
    "availability_zones",
    "subnet_ids",
    "availability_zone",
];

pub(crate) fn semantic_aliases_for(canonical_key: &str) -> &'static [&'static str] {
    match canonical_key {
        "origin_access_control" => &["origin_access_control_id", "oac_id"],
        "waf_web_acl_id" => &["web_acl_id"],
        "subnet_ids" => &["subnets"],
        "logging_destination" => &[
            "log_group_name",
            "log_destination_arn",
            "logging_s3_bucket",
            "s3_bucket",
        ],
        _ => &[],
    }
}

fn extract_identity(
    element_id: &str,
    arn: Option<&str>,
    tf_addr: Option<&str>,
    cfn_logical: Option<&str>,
    cdk_path: Option<&str>,
) -> (String, String) {
    if let Some(a) = arn.filter(|s| !s.is_empty()) {
        return (format!("arn:{a}"), "aws_arn".to_string());
    }
    if let Some(t) = tf_addr.filter(|s| !s.is_empty()) {
        return (format!("tf:{t}"), "terraform_address".to_string());
    }
    if let Some(c) = cfn_logical.filter(|s| !s.is_empty()) {
        return (format!("cfn:{c}"), "cfn_logical_id".to_string());
    }
    if let Some(p) = cdk_path.filter(|s| !s.is_empty()) {
        return (format!("cdk:{p}"), "cdk_construct_path".to_string());
    }
    (format!("id:{element_id}"), "fallback_stable_id".to_string())
}

pub(crate) fn extract_node_identity(n: &p2a_schema::Node) -> (String, String) {
    let arn = n
        .aws_ref
        .as_ref()
        .and_then(|r| r.arn.as_deref())
        .or_else(|| n.metadata.get("arn").and_then(Value::as_str));
    let tf_addr_owned = n
        .iac
        .as_ref()
        .and_then(|s| match (&s.resource_type, &s.resource_name) {
            (Some(t), Some(n)) => Some(format!("{t}.{n}")),
            _ => None,
        })
        .or_else(|| {
            n.metadata
                .get("terraform_address")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let cfn_logical = n.metadata.get("cfn_logical_id").and_then(Value::as_str);
    let cdk_path = n.metadata.get("cdk_construct_path").and_then(Value::as_str);
    extract_identity(&n.id, arn, tf_addr_owned.as_deref(), cfn_logical, cdk_path)
}

pub(crate) fn filter_semantic_props(meta: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for key in TRACKED_SEMANTIC_FIELDS {
        let val = meta.get(*key).or_else(|| {
            semantic_aliases_for(key)
                .iter()
                .find_map(|alias| meta.get(*alias))
        });
        if let Some(v) = val {
            let normalized = if *key == "authorizer_type" {
                v.as_str()
                    .map(|s| Value::String(s.trim().to_ascii_uppercase()))
                    .unwrap_or_else(|| v.clone())
            } else {
                v.clone()
            };
            out.insert((*key).to_string(), normalized);
        }
    }
    out
}

/// Normalizes a canonical `ArchitectureDocument` (diagram, imported IaC, or AWS discovery preview)
/// into a deterministic `SourceGraph`.
pub fn normalize_document_to_source_graph(
    doc: &ArchitectureDocument,
    source_kind: ArchitectureSourceKind,
    source_id: &str,
    observed_at: &str,
) -> Result<SourceGraph, DriftError> {
    let canonical = canonicalize_document(doc);
    let topo_fp = fingerprint_topology(&canonical).map_err(|e| DriftError::FingerprintFailed {
        reason: e.to_string(),
    })?;

    let mut resources = Vec::new();
    let mut relations = Vec::new();
    let mut elem_to_identity: BTreeMap<String, String> = BTreeMap::new();

    for page in &canonical.pages {
        for c in &page.topology.containers {
            if c.id == "aws_cloud" {
                continue;
            }
            let arn = c
                .aws_ref
                .as_ref()
                .and_then(|r| r.arn.as_deref())
                .or_else(|| c.metadata.get("arn").and_then(Value::as_str));
            let tf_addr_owned = c
                .iac
                .as_ref()
                .and_then(|s| match (&s.resource_type, &s.resource_name) {
                    (Some(t), Some(n)) => Some(format!("{t}.{n}")),
                    _ => None,
                })
                .or_else(|| {
                    c.metadata
                        .get("terraform_address")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            let cfn_logical = c.metadata.get("cfn_logical_id").and_then(Value::as_str);
            let cdk_path = c.metadata.get("cdk_construct_path").and_then(Value::as_str);
            let (identity_key, identity_basis) =
                extract_identity(&c.id, arn, tf_addr_owned.as_deref(), cfn_logical, cdk_path);
            elem_to_identity.insert(c.id.clone(), identity_key.clone());

            let resource_type = c
                .iac
                .as_ref()
                .and_then(|s| s.resource_type.clone())
                .unwrap_or_else(|| c.kind.as_str().to_string());

            resources.push(NormalizedResource {
                identity_key,
                identity_basis,
                element_id: c.id.clone(),
                is_container: true,
                resource_type,
                label: c.label.clone(),
                parent_identity: c.parent.clone(),
                arn: arn.map(str::to_string),
                terraform_address: tf_addr_owned,
                cfn_logical_id: cfn_logical.map(str::to_string),
                cdk_construct_path: cdk_path.map(str::to_string),
                properties: filter_semantic_props(&c.metadata),
            });
        }

        for n in &page.topology.nodes {
            let arn = n
                .aws_ref
                .as_ref()
                .and_then(|r| r.arn.as_deref())
                .or_else(|| n.metadata.get("arn").and_then(Value::as_str));
            let tf_addr_owned = n
                .iac
                .as_ref()
                .and_then(|s| match (&s.resource_type, &s.resource_name) {
                    (Some(t), Some(n)) => Some(format!("{t}.{n}")),
                    _ => None,
                })
                .or_else(|| {
                    n.metadata
                        .get("terraform_address")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            let cfn_logical = n.metadata.get("cfn_logical_id").and_then(Value::as_str);
            let cdk_path = n.metadata.get("cdk_construct_path").and_then(Value::as_str);
            let (identity_key, identity_basis) =
                extract_identity(&n.id, arn, tf_addr_owned.as_deref(), cfn_logical, cdk_path);
            elem_to_identity.insert(n.id.clone(), identity_key.clone());

            let resource_type = n
                .iac
                .as_ref()
                .and_then(|s| s.resource_type.clone())
                .or_else(|| n.catalog_ref.as_ref().map(|c| c.slug.clone()))
                .unwrap_or_else(|| n.kind.as_str().to_string());

            resources.push(NormalizedResource {
                identity_key,
                identity_basis,
                element_id: n.id.clone(),
                is_container: false,
                resource_type,
                label: n.label.clone(),
                parent_identity: n.parent.clone(),
                arn: arn.map(str::to_string),
                terraform_address: tf_addr_owned,
                cfn_logical_id: cfn_logical.map(str::to_string),
                cdk_construct_path: cdk_path.map(str::to_string),
                properties: filter_semantic_props(&n.metadata),
            });
        }

        for e in &page.topology.edges {
            if let (Some(from_id), Some(to_id)) =
                (elem_to_identity.get(&e.from), elem_to_identity.get(&e.to))
            {
                relations.push(NormalizedRelation {
                    from_identity: from_id.clone(),
                    to_identity: to_id.clone(),
                    relation: e
                        .relation
                        .map(|r| format!("{r:?}").to_ascii_lowercase())
                        .unwrap_or_else(|| "traffic".to_string()),
                });
            }
        }
    }

    resources.sort_by(|a, b| a.identity_key.cmp(&b.identity_key));
    relations.sort_by(|a, b| {
        a.from_identity
            .cmp(&b.from_identity)
            .then_with(|| a.to_identity.cmp(&b.to_identity))
    });

    Ok(SourceGraph {
        source_kind,
        source_id: source_id.to_string(),
        observed_at: observed_at.to_string(),
        resources,
        relations,
        provenance: SourceProvenance {
            source_kind,
            source_id: source_id.to_string(),
            source_fingerprint: topo_fp,
            observed_at: observed_at.to_string(),
            catalog_hash: canonical
                .meta
                .catalog_ref
                .as_ref()
                .map(|c| c.content_hash.clone()),
            provider: "aws".to_string(),
            account: canonical.meta.aws_account_alias.clone(),
            region: canonical.meta.default_region.clone(),
            confidence: if matches!(
                source_kind,
                ArchitectureSourceKind::AwsAccount | ArchitectureSourceKind::TerraformState
            ) {
                "high".to_string()
            } else {
                "medium".to_string()
            },
        },
    })
}

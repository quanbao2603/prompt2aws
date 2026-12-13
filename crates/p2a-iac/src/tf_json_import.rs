//! Pure offline Terraform `show -json` Plan/State importer (`ECA-4`, §6 C2).
//!
//! Strictly offline (never touches remote backends) and redacts all `sensitive_values` and
//! credential-like properties before returning preview topology.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, AwsRefSource, AwsResourceRef, CatalogEntryKind,
    CatalogRef, Container, ContainerIacSlot, ContainerKind, DocumentMeta, FlowDirection, Node,
    NodeIacSlot, Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use crate::hcl_validate::MAX_HCL_BYTES;
use crate::tf_import::{
    map_terraform_resource_type, sanitize_stable_id, IacImportPreview, OpaqueIacResource, TfMapping,
};
use crate::{IacError, IacWarning};

/// Maximum Terraform `show -json` payload size accepted offline.
pub const MAX_TF_JSON_BYTES: usize = MAX_HCL_BYTES * 4;

struct TfJsonImportBuilder {
    containers: Vec<Container>,
    nodes: Vec<Node>,
    unknown_resources: Vec<OpaqueIacResource>,
    warnings: Vec<IacWarning>,
    seen_addresses: BTreeSet<String>,
    redactor: Redactor,
}

impl TfJsonImportBuilder {
    fn new(source_id: &str) -> Self {
        Self {
            containers: vec![Container {
                id: "aws_cloud".to_string(),
                kind: ContainerKind::AwsCloud,
                label: "AWS Cloud (Terraform JSON)".to_string(),
                subtitle: Some(source_id.to_string()),
                parent: None,
                icon_ref: None,
                border_style: None,
                metadata: BTreeMap::new(),
                iac: None,
                aws_ref: None,
            }],
            nodes: Vec::new(),
            unknown_resources: Vec::new(),
            warnings: Vec::new(),
            seen_addresses: BTreeSet::new(),
            redactor: Redactor::new(),
        }
    }

    fn ingest_resource(&mut self, res: &Value) {
        let addr = res
            .get("address")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let rtype = res.get("type").and_then(Value::as_str).unwrap_or_default();
        let rname = res.get("name").and_then(Value::as_str).unwrap_or(addr);
        if addr.is_empty() || rtype.is_empty() || !self.seen_addresses.insert(addr.to_string()) {
            return;
        }

        let sensitive_keys = extract_sensitive_keys(res);
        let (metadata, arn_opt, body_hint) =
            extract_tf_json_metadata(addr, rtype, res, &sensitive_keys, &self.redactor);
        let stable_id = sanitize_stable_id("tf_", addr);
        let aws_ref = arn_opt.map(|arn| AwsResourceRef {
            arn: Some(arn),
            resource_id: None,
            region: Some("us-east-1".to_string()),
            source: AwsRefSource::Manual,
        });

        match map_terraform_resource_type(rtype, &body_hint) {
            Some(TfMapping::Container(ckind)) => {
                self.containers.push(Container {
                    id: stable_id,
                    kind: ckind,
                    label: rname.to_string(),
                    subtitle: Some(rtype.to_string()),
                    parent: Some("aws_cloud".to_string()),
                    icon_ref: None,
                    border_style: None,
                    metadata,
                    iac: Some(ContainerIacSlot {
                        resource_type: Some(rtype.to_string()),
                        resource_name: Some(rname.to_string()),
                        custom_args: BTreeMap::new(),
                    }),
                    aws_ref,
                });
            }
            Some(TfMapping::Node {
                slug,
                entry_id,
                category,
                kind,
            }) => {
                let is_bedrock_sub = matches!(
                    rtype,
                    "aws_bedrock_guardrail" | "aws_bedrock_model_invocation_logging_configuration"
                );
                let mut clean_meta = metadata;
                if is_bedrock_sub {
                    if let Some(v) = clean_meta.remove("terraform_type") {
                        clean_meta.insert("terraform_guardrail_type".to_string(), v);
                    }
                }
                self.nodes.push(Node {
                    id: stable_id,
                    kind,
                    label: rname.to_string(),
                    subtitle: Some(rtype.to_string()),
                    parent: Some("aws_cloud".to_string()),
                    catalog_ref: Some(CatalogRef {
                        catalog_id: "aws-icons".to_string(),
                        entry_id: entry_id.to_string(),
                        kind: CatalogEntryKind::Service,
                        category: Some(category.to_string()),
                        slug: slug.to_string(),
                        asset: None,
                        service_entry_id: None,
                        aliases: Vec::new(),
                        catalog_content_hash: None,
                    }),
                    icon_ref: None,
                    metadata: clean_meta,
                    iac: if is_bedrock_sub {
                        None
                    } else {
                        Some(NodeIacSlot {
                            resource_type: Some(rtype.to_string()),
                            resource_name: Some(rname.to_string()),
                            custom_args: BTreeMap::new(),
                        })
                    },
                    pricing: None,
                    simulation: None,
                    aws_ref,
                    custom_data: BTreeMap::new(),
                });
            }
            None => {
                self.unknown_resources.push(OpaqueIacResource {
                    address: addr.to_string(),
                    resource_type: rtype.to_string(),
                    raw_summary: format!("Redacted Terraform JSON resource ({rtype})"),
                });
                self.warnings.push(IacWarning {
                    code: "IAC_UNKNOWN_RESOURCE".to_string(),
                    element_id: addr.to_string(),
                    message: format!("Terraform JSON resource '{rtype}' preserved as opaque"),
                });
            }
        }
    }
}

/// Imports a Terraform `terraform show -json` state or plan JSON payload completely offline.
pub fn import_terraform_json(
    source_id: &str,
    json_text: &str,
) -> Result<IacImportPreview, IacError> {
    if json_text.len() > MAX_TF_JSON_BYTES {
        return Err(IacError::LimitExceeded {
            limit: "terraform_json_bytes",
            actual: json_text.len(),
            max: MAX_TF_JSON_BYTES,
        });
    }
    let root: Value = serde_json::from_str(json_text).map_err(|e| IacError::ParseError {
        format: "Terraform JSON",
        reason: e.to_string(),
    })?;

    let mut raw_resources: Vec<&Value> = Vec::new();
    for root_key in ["values", "planned_values", "prior_state"] {
        if let Some(rm) = root.get(root_key).and_then(|v| v.get("root_module")) {
            collect_module_resources(rm, &mut raw_resources, 0);
        }
    }

    let mut builder = TfJsonImportBuilder::new(source_id);
    for res in raw_resources {
        builder.ingest_resource(res);
    }

    let mapped_count = builder.containers.len().saturating_sub(1) + builder.nodes.len();
    let doc = build_tf_json_document(source_id, builder.containers, builder.nodes);

    Ok(IacImportPreview {
        source_kind: "terraform_state_plan_json".to_string(),
        source_id: source_id.to_string(),
        document: doc,
        mapped_count,
        unknown_resources: builder.unknown_resources,
        warnings: builder.warnings,
        validation: None,
        requires_approval: true,
    })
}

fn extract_sensitive_keys(res: &Value) -> BTreeSet<String> {
    res.get("sensitive_values")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter(|(_, v)| v.as_bool() == Some(true) || v.is_object())
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn extract_tf_json_metadata(
    addr: &str,
    rtype: &str,
    res: &Value,
    sensitive_keys: &BTreeSet<String>,
    redactor: &Redactor,
) -> (BTreeMap<String, Value>, Option<String>, String) {
    let mut metadata = BTreeMap::new();
    metadata.insert("terraform_address".to_string(), json!(addr));
    metadata.insert("terraform_type".to_string(), json!(rtype));
    let mut arn_opt: Option<String> = None;
    let mut body_hint = String::new();

    if let Some(vals) = res.get("values").and_then(Value::as_object) {
        for (k, v) in vals {
            if sensitive_keys.contains(k)
                || (!v.is_boolean()
                    && (k.to_ascii_lowercase().contains("password")
                        || k.to_ascii_lowercase().contains("secret")
                        || k.to_ascii_lowercase().contains("token")))
            {
                metadata.insert(k.clone(), json!("[REDACTED_SENSITIVE_STATE]"));
                continue;
            }
            if k == "arn" {
                if let Some(a) = v.as_str() {
                    arn_opt = Some(a.to_string());
                }
            }
            let mut cloned = v.clone();
            redactor.redact_json_value(&mut cloned);
            if k == "map_public_ip_on_launch" && cloned.as_bool() == Some(true) {
                body_hint.push_str("map_public_ip_on_launch = true");
            }
            if matches!(
                k.as_str(),
                "id" | "arn"
                    | "vpc_id"
                    | "subnet_id"
                    | "availability_zone"
                    | "storage_encrypted"
                    | "multi_az"
                    | "publicly_accessible"
                    | "backup_retention_period"
                    | "bucket"
                    | "function_name"
                    | "desired_count"
                    | "az_count"
                    | "subnet_ids"
                    | "subnets"
                    | "authorizer_type"
                    | "throttling_rate_limit"
                    | "throttling_burst_limit"
                    | "guardrail_id"
                    | "guardrails_enabled"
                    | "invocation_logging_enabled"
                    | "waf_web_acl_id"
                    | "origin_access_control"
            ) {
                metadata.insert(k.clone(), cloned);
            } else if k == "web_acl_id" {
                metadata.insert("waf_web_acl_id".to_string(), cloned);
            } else if k == "origin_access_control_id" {
                metadata.insert("origin_access_control".to_string(), cloned);
                metadata.insert("oac_enabled".to_string(), json!(true));
            } else if k == "block_public_acls" && cloned.as_bool() == Some(true) {
                let b_pol = vals
                    .get("block_public_policy")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if b_pol {
                    metadata.insert("public_access_block".to_string(), json!(true));
                }
            }
        }
    }
    (metadata, arn_opt, body_hint)
}

fn build_tf_json_document(
    source_id: &str,
    containers: Vec<Container>,
    nodes: Vec<Node>,
) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: sanitize_stable_id("tfjson_", source_id),
            title: format!("Terraform State/Plan Import — {source_id}"),
            description: Some(
                "Read-only offline Terraform JSON import (sensitive values redacted)".to_string(),
            ),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["terraform-json".to_string(), "import".to_string()],
        },
        profiles: DocumentProfiles::default(),
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Imported Terraform JSON".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers,
                nodes,
                edges: Vec::new(),
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        }],
        extensions: BTreeMap::new(),
    }
}

fn collect_module_resources<'a>(module: &'a Value, out: &mut Vec<&'a Value>, depth: usize) {
    if depth > 16 {
        return;
    }
    if let Some(arr) = module.get("resources").and_then(Value::as_array) {
        for r in arr {
            out.push(r);
        }
    }
    if let Some(children) = module.get("child_modules").and_then(Value::as_array) {
        for child in children {
            collect_module_resources(child, out, depth + 1);
        }
    }
}

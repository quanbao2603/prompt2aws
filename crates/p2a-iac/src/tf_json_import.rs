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
use p2a_security::Redactor;
use serde_json::{json, Value};

use crate::hcl_validate::MAX_HCL_BYTES;
use crate::tf_import::{
    map_terraform_resource_type, sanitize_stable_id, IacImportPreview, OpaqueIacResource, TfMapping,
};
use crate::IacWarning;

/// Imports a Terraform `terraform show -json` state or plan JSON payload completely offline.
pub fn import_terraform_json(source_id: &str, json_text: &str) -> Result<IacImportPreview, String> {
    if json_text.len() > MAX_HCL_BYTES * 4 {
        return Err(format!(
            "Terraform JSON exceeds max offline import budget ({} bytes)",
            json_text.len()
        ));
    }
    let root: Value =
        serde_json::from_str(json_text).map_err(|e| format!("invalid Terraform JSON: {e}"))?;

    let mut raw_resources: Vec<&Value> = Vec::new();
    for root_key in ["values", "planned_values", "prior_state"] {
        if let Some(rm) = root.get(root_key).and_then(|v| v.get("root_module")) {
            collect_module_resources(rm, &mut raw_resources, 0);
        }
    }

    let redactor = Redactor::new();
    let mut containers = vec![Container {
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
    }];
    let mut nodes: Vec<Node> = Vec::new();
    let mut unknown_resources: Vec<OpaqueIacResource> = Vec::new();
    let mut warnings: Vec<IacWarning> = Vec::new();
    let mut seen_addresses = BTreeSet::new();

    for res in raw_resources {
        let addr = res
            .get("address")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let rtype = res.get("type").and_then(Value::as_str).unwrap_or_default();
        let rname = res.get("name").and_then(Value::as_str).unwrap_or(addr);
        if addr.is_empty() || rtype.is_empty() || !seen_addresses.insert(addr.to_string()) {
            continue;
        }

        let sensitive_keys: BTreeSet<String> = res
            .get("sensitive_values")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter(|(_, v)| v.as_bool() == Some(true) || v.is_object())
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();

        let mut metadata = BTreeMap::new();
        metadata.insert("terraform_address".to_string(), json!(addr));
        metadata.insert("terraform_type".to_string(), json!(rtype));
        let mut arn_opt: Option<String> = None;
        let mut body_hint = String::new();

        if let Some(vals) = res.get("values").and_then(Value::as_object) {
            for (k, v) in vals {
                if sensitive_keys.contains(k)
                    || k.to_ascii_lowercase().contains("password")
                    || k.to_ascii_lowercase().contains("secret")
                    || k.to_ascii_lowercase().contains("token")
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
                        | "storage_encrypted"
                        | "multi_az"
                        | "publicly_accessible"
                        | "backup_retention_period"
                        | "bucket"
                        | "function_name"
                ) {
                    metadata.insert(k.clone(), cloned);
                }
            }
        }

        let stable_id = sanitize_stable_id("tf_", addr);
        let aws_ref = arn_opt.map(|arn| AwsResourceRef {
            arn: Some(arn),
            resource_id: None,
            region: Some("us-east-1".to_string()),
            source: AwsRefSource::Manual,
        });

        match map_terraform_resource_type(rtype, &body_hint) {
            Some(TfMapping::Container(ckind)) => {
                containers.push(Container {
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
                nodes.push(Node {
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
                    metadata,
                    iac: Some(NodeIacSlot {
                        resource_type: Some(rtype.to_string()),
                        resource_name: Some(rname.to_string()),
                        custom_args: BTreeMap::new(),
                    }),
                    pricing: None,
                    simulation: None,
                    aws_ref,
                    custom_data: BTreeMap::new(),
                });
            }
            None => {
                unknown_resources.push(OpaqueIacResource {
                    address: addr.to_string(),
                    resource_type: rtype.to_string(),
                    raw_summary: format!("Redacted Terraform JSON resource ({rtype})"),
                });
                warnings.push(IacWarning {
                    code: "IAC_UNKNOWN_RESOURCE".to_string(),
                    element_id: addr.to_string(),
                    message: format!("Terraform JSON resource '{rtype}' preserved as opaque"),
                });
            }
        }
    }

    let mapped_count = containers.len().saturating_sub(1) + nodes.len();
    let doc = ArchitectureDocument {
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
    };

    Ok(IacImportPreview {
        source_kind: "terraform_state_plan_json".to_string(),
        source_id: source_id.to_string(),
        document: doc,
        mapped_count,
        unknown_resources,
        warnings,
        validation: None,
        requires_approval: true,
    })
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

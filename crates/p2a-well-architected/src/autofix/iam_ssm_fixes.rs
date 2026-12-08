//! Evidence-gated Auto-Fix proposals for SSM SecureString CMK (`SEC-SSM-SECURESTRING-KMS-001`)
//! and IAM least-privilege narrowing (`SEC-IAM-WILDCARD-001`).

use p2a_schema::{ArchitectureDocument, Node};
use serde_json::{json, Value};

use crate::autofix::{merge_node_metadata_op, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{ArchitectureFinding, FindingStatus};
use crate::rules::helpers::{doc_policy_str, meta_str};
use crate::rules::security::iam::{
    collect_statements, evaluate_statement_broadness, extract_iam_narrowing_evidence,
    parse_policy_value, statement_has_broad_principal, IamNarrowingEvidence, StatementAssessment,
};

pub(crate) fn identified_ssm_cmk<'a>(
    doc: &'a ArchitectureDocument,
    node: &'a Node,
) -> Option<&'a str> {
    meta_str(
        &node.metadata,
        &["selected_kms_key_id", "policy_kms_key_id", "target_cmk_id"],
    )
    .or_else(|| doc_policy_str(doc, &["ssm_cmk_key_id", "selected_kms_key_id"]))
    .map(str::trim)
    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("alias/aws/ssm"))
}

pub(crate) fn can_fix_ssm_securestring(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    node: &Node,
) -> bool {
    if finding.status != FindingStatus::Open {
        return false;
    }
    let is_secure_string = meta_str(&node.metadata, &["parameter_type", "type", "ssm_type"])
        .is_some_and(|t| t.eq_ignore_ascii_case("SecureString"));
    is_secure_string && identified_ssm_cmk(doc, node).is_some()
}

pub(crate) fn fix_ssm_securestring_kms(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    if ctx.finding.status != FindingStatus::Open {
        return Err(WellArchitectedError::InvalidInput {
            reason: "cannot auto-fix SSM SecureString finding without policy violation evidence"
                .to_string(),
        });
    }
    let (page, node) = ctx.target_node()?;
    let is_secure_string = meta_str(&node.metadata, &["parameter_type", "type", "ssm_type"])
        .is_some_and(|t| t.eq_ignore_ascii_case("SecureString"));
    if !is_secure_string {
        return Err(WellArchitectedError::InvalidInput {
            reason: "manual remediation required for non-SecureString SSM parameter".to_string(),
        });
    }
    let cmk = identified_ssm_cmk(ctx.doc, node).ok_or_else(|| WellArchitectedError::InvalidInput {
        reason: "no existing customer-managed KMS key (CMK) identified; refusing to fabricate or provision a KMS key".to_string(),
    })?;

    let mut updates = vec![("key_id", json!(cmk))];
    if node.metadata.contains_key("kms_key_id") {
        updates.push(("kms_key_id", json!(cmk)));
    }
    let op = merge_node_metadata_op(node, &updates);
    Ok(ctx.build_plan(
        &page.id,
        format!(
            "Assign existing CMK '{}' to SecureString parameter '{}'",
            cmk, node.label
        ),
        "Applies the policy-specified existing CMK to the SecureString parameter without fabricating or rotating keys (ensure caller IAM role has kms:Decrypt on this CMK).".to_string(),
        vec![op],
    ))
}

pub(crate) fn can_fix_iam_wildcard(finding: &ArchitectureFinding, node: &Node) -> bool {
    if finding.status != FindingStatus::Open {
        return false;
    }
    let Some(pval) = parse_policy_value(node) else {
        return false;
    };
    !collect_statements(&pval).is_empty() && extract_iam_narrowing_evidence(node).is_some()
}

fn narrow_statement(
    stmt: &serde_json::Map<String, Value>,
    ev: &IamNarrowingEvidence,
) -> serde_json::Map<String, Value> {
    if !matches!(
        evaluate_statement_broadness(stmt),
        StatementAssessment::Broad { .. }
    ) {
        return stmt.clone();
    }
    let mut updated = stmt.clone();
    if updated.contains_key("Action") || !updated.contains_key("actions") {
        updated.insert("Action".to_string(), json!(ev.actions));
        updated.remove("actions");
    } else {
        updated.insert("actions".to_string(), json!(ev.actions));
    }

    if updated.contains_key("Resource") || !updated.contains_key("resources") {
        updated.insert("Resource".to_string(), json!(ev.resources));
        updated.remove("resources");
    } else {
        updated.insert("resources".to_string(), json!(ev.resources));
    }

    if statement_has_broad_principal(stmt) {
        if let Some(ref prin) = ev.principal {
            if updated.contains_key("Principal") || !updated.contains_key("principal") {
                updated.insert("Principal".to_string(), prin.clone());
                updated.remove("principal");
            } else {
                updated.insert("principal".to_string(), prin.clone());
            }
        }
    }
    updated
}

pub(crate) fn fix_iam_wildcard(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    if ctx.finding.status != FindingStatus::Open {
        return Err(WellArchitectedError::InvalidInput {
            reason: "cannot narrow IAM policy without confirmed overly-broad finding".to_string(),
        });
    }
    let (page, node) = ctx.target_node()?;
    let ev = extract_iam_narrowing_evidence(node).ok_or_else(|| {
        WellArchitectedError::InvalidInput {
            reason: "manual remediation required: exact API/action/resource/principal evidence is absent; refusing blind wildcard rewrite".to_string(),
        }
    })?;
    let pval = parse_policy_value(node).ok_or_else(|| WellArchitectedError::InvalidInput {
        reason: "IAM policy metadata is missing or unstructured; manual remediation required"
            .to_string(),
    })?;
    if collect_statements(&pval).is_empty() {
        return Err(WellArchitectedError::InvalidInput {
            reason: "IAM policy lacks structured statements; manual remediation required"
                .to_string(),
        });
    }

    let op = if node.metadata.contains_key("policy") {
        let new_policy = match pval {
            Value::Object(mut obj) => {
                if let Some(stmt_val) = obj.get_mut("Statement") {
                    match stmt_val {
                        Value::Array(arr) => {
                            let next: Vec<Value> = arr
                                .iter()
                                .map(|item| match item.as_object() {
                                    Some(m) => Value::Object(narrow_statement(m, &ev)),
                                    None => item.clone(),
                                })
                                .collect();
                            *stmt_val = Value::Array(next);
                        }
                        Value::Object(m) => {
                            *stmt_val = Value::Object(narrow_statement(m, &ev));
                        }
                        _ => {}
                    }
                    Value::Object(obj)
                } else {
                    Value::Object(narrow_statement(&obj, &ev))
                }
            }
            other => other,
        };
        merge_node_metadata_op(node, &[("policy", new_policy)])
    } else {
        let mut updates = vec![
            ("actions", json!(ev.actions)),
            ("resources", json!(ev.resources)),
        ];
        if let Some(ref prin) = ev.principal {
            if node.metadata.contains_key("principal")
                || node.metadata.contains_key("Principal")
                || pval.as_object().is_some_and(statement_has_broad_principal)
            {
                updates.push(("principal", prin.clone()));
            }
        }
        merge_node_metadata_op(node, &updates)
    };

    Ok(ctx.build_plan(
        &page.id,
        format!(
            "Narrow overly broad IAM permissions on '{}' using verified evidence",
            node.label
        ),
        "Narrows only the overly broad IAM statement(s) to verified API actions, scoped resource ARNs, and principals while preserving existing valid permissions.".to_string(),
        vec![op],
    ))
}

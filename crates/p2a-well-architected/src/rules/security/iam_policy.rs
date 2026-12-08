//! AWS IAM policy parsing, action-scoping semantics, and narrowing evidence extraction.

use p2a_schema::Node;
use serde_json::Value;

/// AWS IAM actions that do not support resource-level ARN permissions and legitimately require
/// `Resource: "*"` per AWS Service Authorization Reference.
const NON_RESOURCE_SCOPED_EXACT: &[&str] = &[
    "sts:getcalleridentity",
    "sts:decodeauthorizationmessage",
    "cloudwatch:putmetricdata",
    "cloudwatch:listmetrics",
    "cloudwatch:getmetricdata",
    "cloudwatch:getmetricstatistics",
    "logs:describeloggroups",
    "logs:describedestinations",
    "ssm:describeparameters",
    "bedrock:listfoundationmodels",
    "bedrock:getfoundationmodel",
    "bedrock:listcustommodels",
    "bedrock:listinferenceprofiles",
    "lambda:listfunctions",
    "lambda:getaccountsettings",
    "s3:listallmybuckets",
    "s3:getaccountpublicaccessblock",
    "iam:getaccountsummary",
    "secretsmanager:listsecrets",
    "events:listeventbuses",
    "xray:puttracesegments",
    "xray:puttelemetryrecords",
    "tag:getresources",
];

const NON_RESOURCE_SCOPED_PREFIXES: &[&str] = &[
    "ec2:describe",
    "iam:list",
    "kms:list",
    "cloudwatch:describe",
    "support:",
];

pub(crate) fn is_non_resource_scoped_action(action: &str) -> bool {
    let norm = action.trim().to_ascii_lowercase();
    if norm == "*" || norm.ends_with(":*") {
        return false;
    }
    NON_RESOURCE_SCOPED_EXACT.contains(&norm.as_str())
        || NON_RESOURCE_SCOPED_PREFIXES
            .iter()
            .any(|pfx| norm.starts_with(pfx))
}

pub(crate) fn is_broad_action_wildcard(action: &str) -> bool {
    let norm = action.trim();
    norm == "*" || norm.ends_with(":*")
}

#[derive(Debug, Clone)]
pub(crate) struct IamNarrowingEvidence {
    pub(crate) actions: Vec<String>,
    pub(crate) resources: Vec<String>,
    pub(crate) principal: Option<Value>,
}

pub(crate) fn extract_iam_narrowing_evidence(node: &Node) -> Option<IamNarrowingEvidence> {
    let ev_obj = node
        .metadata
        .get("narrowing_evidence")
        .and_then(Value::as_object);
    let actions = ev_obj
        .and_then(|m| m.get("actions"))
        .or_else(|| node.metadata.get("required_actions"))
        .map(extract_string_list)
        .unwrap_or_default();
    let resources = ev_obj
        .and_then(|m| m.get("resources"))
        .or_else(|| node.metadata.get("required_resources"))
        .map(extract_string_list)
        .unwrap_or_default();

    if actions.is_empty() || resources.is_empty() {
        return None;
    }
    if actions.iter().any(|a| is_broad_action_wildcard(a)) {
        return None;
    }
    let has_resource_wildcard = resources.iter().any(|r| r.trim() == "*");
    if has_resource_wildcard && !actions.iter().all(|a| is_non_resource_scoped_action(a)) {
        return None;
    }

    let principal = ev_obj
        .and_then(|m| m.get("principal"))
        .or_else(|| node.metadata.get("required_principal"))
        .cloned();

    let policy_val = parse_policy_value(node);
    if let Some(ref pval) = policy_val {
        let stmts = collect_statements(pval);
        let needs_principal = stmts.iter().any(|s| statement_has_broad_principal(s));
        if needs_principal && principal.is_none() {
            return None;
        }
    }

    Some(IamNarrowingEvidence {
        actions,
        resources,
        principal,
    })
}

pub(crate) fn parse_policy_value(node: &Node) -> Option<Value> {
    if let Some(v) = node.metadata.get("policy") {
        if let Some(s) = v.as_str() {
            if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                return Some(parsed);
            }
        }
        return Some(v.clone());
    }
    if let Some(actions) = node.metadata.get("actions") {
        let mut obj = serde_json::Map::new();
        obj.insert("Action".to_string(), actions.clone());
        if let Some(res) = node.metadata.get("resources") {
            obj.insert("Resource".to_string(), res.clone());
        }
        if let Some(eff) = node.metadata.get("effect") {
            obj.insert("Effect".to_string(), eff.clone());
        }
        if let Some(prin) = node.metadata.get("principal") {
            obj.insert("Principal".to_string(), prin.clone());
        }
        return Some(Value::Object(obj));
    }
    None
}

pub(crate) fn collect_statements(val: &Value) -> Vec<&serde_json::Map<String, Value>> {
    if let Some(obj) = val.as_object() {
        if let Some(stmt) = obj.get("Statement") {
            if let Some(arr) = stmt.as_array() {
                return arr.iter().filter_map(Value::as_object).collect();
            }
            if let Some(single) = stmt.as_object() {
                return vec![single];
            }
        }
        if obj.contains_key("Action")
            || obj.contains_key("actions")
            || obj.contains_key("Resource")
            || obj.contains_key("resources")
            || obj.contains_key("Principal")
            || obj.contains_key("principal")
        {
            return vec![obj];
        }
    }
    Vec::new()
}

pub(crate) fn extract_string_list(val: &Value) -> Vec<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![trimmed.to_string()]
            }
        }
        Value::Array(arr) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn statement_has_broad_principal(stmt: &serde_json::Map<String, Value>) -> bool {
    let Some(prin) = stmt.get("Principal").or_else(|| stmt.get("principal")) else {
        return false;
    };
    if prin.as_str().is_some_and(|s| s.trim() == "*") {
        return true;
    }
    if let Some(obj) = prin.as_object() {
        return obj.values().any(|v| {
            extract_string_list(v)
                .iter()
                .any(|s| s == "*" || s.ends_with(":root"))
        });
    }
    false
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StatementAssessment {
    Valid,
    Broad { reason: String },
    Unknown,
}

pub(crate) fn evaluate_statement_broadness(
    stmt: &serde_json::Map<String, Value>,
) -> StatementAssessment {
    let effect = stmt
        .get("Effect")
        .or_else(|| stmt.get("effect"))
        .and_then(Value::as_str)
        .unwrap_or("Allow");
    if effect.eq_ignore_ascii_case("Deny") {
        return StatementAssessment::Valid;
    }

    let actions = stmt
        .get("Action")
        .or_else(|| stmt.get("actions"))
        .map(extract_string_list)
        .unwrap_or_default();
    let resources = stmt
        .get("Resource")
        .or_else(|| stmt.get("resources"))
        .map(extract_string_list)
        .unwrap_or_default();
    let has_condition = stmt.contains_key("Condition") || stmt.contains_key("condition");

    if actions.iter().any(|a| is_broad_action_wildcard(a)) {
        return StatementAssessment::Broad {
            reason: format!("broad action wildcard in {:?}", actions),
        };
    }

    if statement_has_broad_principal(stmt) && !has_condition {
        return StatementAssessment::Broad {
            reason: "unrestricted Principal '*' without Condition".to_string(),
        };
    }

    if resources.iter().any(|r| r == "*") {
        if actions.is_empty() {
            return StatementAssessment::Unknown;
        }
        let resource_scoped: Vec<&String> = actions
            .iter()
            .filter(|a| !is_non_resource_scoped_action(a))
            .collect();
        if !resource_scoped.is_empty() && !has_condition {
            return StatementAssessment::Broad {
                reason: format!(
                    "resource-scoped action(s) {:?} use Resource: '*'",
                    resource_scoped
                ),
            };
        }
    }

    if actions.is_empty() {
        return StatementAssessment::Unknown;
    }
    StatementAssessment::Valid
}

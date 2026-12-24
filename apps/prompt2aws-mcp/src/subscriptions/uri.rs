//! Subscription URI validation, filter parsing, and target policy checks (`M3-1`).

use std::collections::BTreeSet;

use p2a_application::EffectiveMcpPolicy;
use serde_json::Value;

use super::parse::{ModernListenSpec, SubscribableTarget, MAX_URIS_PER_SUBSCRIPTION};
use crate::resource_policy::{
    is_resource_policy_visible, policy_denied_resource_err, resource_mapped_tool,
    resource_required_toolset, validate_resource_id,
};
use crate::tools::ToolToolset;

pub(crate) fn parse_modern_listen_params(
    params: &Value,
    enabled_toolsets: &BTreeSet<ToolToolset>,
) -> Result<ModernListenSpec, (i32, String)> {
    let Some(params_obj) = params.as_object() else {
        return Err((-32602, "invalid params: expected JSON object".to_string()));
    };
    for legacy_key in ["uri", "uris", "notificationTypes", "types", "filter"] {
        if params_obj.contains_key(legacy_key) {
            return Err((
                -32602,
                format!(
                    "unsupported legacy subscription parameter '{legacy_key}'; use params.notifications.{{toolsListChanged, promptsListChanged, resourcesListChanged, resourceSubscriptions}}"
                ),
            ));
        }
    }

    let notif_obj = match params_obj.get("notifications") {
        None => serde_json::Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => {
            return Err((
                -32602,
                "invalid 'notifications': expected JSON object".to_string(),
            ));
        }
    };
    for legacy_key in ["uri", "uris", "notificationTypes", "types"] {
        if notif_obj.contains_key(legacy_key) {
            return Err((
                -32602,
                format!("unsupported key '{legacy_key}' inside params.notifications"),
            ));
        }
    }

    let req_tools = parse_optional_bool(&notif_obj, "toolsListChanged")?;
    let _req_prompts = parse_optional_bool(&notif_obj, "promptsListChanged")?;
    let req_resources = parse_optional_bool(&notif_obj, "resourcesListChanged")?;

    let mut raw_uris = Vec::new();
    if let Some(arr_val) = notif_obj.get("resourceSubscriptions") {
        let arr = arr_val.as_array().ok_or_else(|| {
            (
                -32602,
                "invalid 'notifications.resourceSubscriptions': expected string array".to_string(),
            )
        })?;
        for item in arr {
            let s = item.as_str().ok_or_else(|| {
                (
                    -32602,
                    "invalid 'notifications.resourceSubscriptions' entry: expected string"
                        .to_string(),
                )
            })?;
            raw_uris.push(s.to_string());
        }
    }

    if raw_uris.len() > MAX_URIS_PER_SUBSCRIPTION {
        return Err((
            -32602,
            format!("subscriptions/listen exceeds maximum {MAX_URIS_PER_SUBSCRIPTION} URIs"),
        ));
    }

    let mut seen = BTreeSet::new();
    let mut targets = Vec::with_capacity(raw_uris.len());
    for raw in raw_uris {
        let clean = raw.trim();
        let target = validate_subscribable_uri(clean, enabled_toolsets)?;
        if seen.insert(clean.to_string()) {
            targets.push((clean.to_string(), target));
        }
    }

    Ok(ModernListenSpec {
        targets,
        notify_tools_list_changed: req_tools,
        notify_prompts_list_changed: false,
        notify_resources_list_changed: req_resources,
    })
}

fn parse_optional_bool(
    map: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<bool, (i32, String)> {
    match map.get(key) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err((
            -32602,
            format!("invalid 'notifications.{key}': expected boolean"),
        )),
    }
}

pub(crate) fn validate_subscribable_uri(
    uri: &str,
    enabled_toolsets: &BTreeSet<ToolToolset>,
) -> Result<SubscribableTarget, (i32, String)> {
    if uri.is_empty()
        || uri.len() > 512
        || uri.contains("..")
        || uri.contains('\\')
        || uri.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err((-32602, format!("invalid subscription URI '{uri}'")));
    }
    let base = uri.split_once('?').map_or(uri, |(b, _)| b);
    match base {
        "p2a://documents" => Ok(SubscribableTarget::DocumentCollection),
        "p2a://proposals" => {
            if !enabled_toolsets.contains(&ToolToolset::Lifecycle) {
                return Err((
                    -32601,
                    format!("MCP resource '{base}' is disabled by active toolset policy"),
                ));
            }
            Ok(SubscribableTarget::ProposalCollection)
        }
        "p2a://catalog/summary" => Ok(SubscribableTarget::CatalogSummary),
        "p2a://samples" => {
            if !(enabled_toolsets.contains(&ToolToolset::Core)
                || enabled_toolsets.contains(&ToolToolset::Workbench))
            {
                return Err((
                    -32601,
                    format!("MCP resource '{base}' is disabled by active toolset policy"),
                ));
            }
            Ok(SubscribableTarget::Samples)
        }
        "p2a://models" => {
            if !enabled_toolsets.contains(&ToolToolset::Ai) {
                return Err((
                    -32601,
                    format!("MCP resource '{base}' is disabled by active toolset policy"),
                ));
            }
            Ok(SubscribableTarget::Models)
        }
        _ => {
            let Some(req_ts) = resource_required_toolset(base) else {
                return Err((-32602, format!("unsupported subscription URI '{uri}'")));
            };
            if !enabled_toolsets.contains(&req_ts) {
                return Err((
                    -32601,
                    format!("MCP resource '{base}' is disabled by active toolset policy"),
                ));
            }
            if let Some(rest) = base.strip_prefix("p2a://documents/") {
                if let Some((doc_id, _)) = rest.rsplit_once('/') {
                    let clean_id = validate_resource_id(doc_id)?;
                    return Ok(SubscribableTarget::DocumentResource {
                        doc_id: clean_id.to_string(),
                    });
                }
            }
            if let Some(rest) = base.strip_prefix("p2a://proposals/") {
                let clean_id = validate_resource_id(rest)?;
                return Ok(SubscribableTarget::ProposalResource {
                    proposal_id: clean_id.to_string(),
                });
            }
            Err((-32602, format!("unsupported subscription URI '{uri}'")))
        }
    }
}

pub(crate) fn check_subscription_targets_allowed(
    policy: &EffectiveMcpPolicy,
    targets: &[(String, SubscribableTarget)],
) -> Result<(), (i32, String)> {
    for (uri, target) in targets {
        let allowed = match target {
            SubscribableTarget::DocumentCollection | SubscribableTarget::CatalogSummary => {
                policy.allowed_toolsets.contains("core")
            }
            SubscribableTarget::Samples => {
                policy.allowed_toolsets.contains("core")
                    || policy.allowed_toolsets.contains("workbench")
            }
            SubscribableTarget::Models => policy.allowed_toolsets.contains("ai"),
            SubscribableTarget::ProposalCollection
            | SubscribableTarget::ProposalResource { .. } => {
                policy.allowed_toolsets.contains("lifecycle")
            }
            SubscribableTarget::DocumentResource { .. } => {
                let base = uri.split_once('?').map_or(uri.as_str(), |(b, _)| b);
                resource_required_toolset(base)
                    .is_some_and(|ts| policy.allowed_toolsets.contains(ts.as_str()))
            }
        };
        if !allowed {
            return Err((
                -32601,
                format!(
                    "subscription target '{uri}' is disabled by active toolset/workspace policy"
                ),
            ));
        }
        let base = uri.split_once('?').map_or(uri.as_str(), |(b, _)| b);
        if !is_resource_policy_visible(policy, base) {
            return Err(policy_denied_resource_err(uri, resource_mapped_tool(base)));
        }
    }
    Ok(())
}

pub(crate) fn policy_toolsets(policy: &EffectiveMcpPolicy) -> BTreeSet<ToolToolset> {
    ToolToolset::all()
        .into_iter()
        .filter(|ts| policy.allowed_toolsets.contains(ts.as_str()))
        .collect()
}

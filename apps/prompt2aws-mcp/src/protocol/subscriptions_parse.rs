//! Subscription URI validation, filter parsing, and WAL delta matching (`M3-1`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_application::EffectiveMcpPolicy;
use serde_json::{json, Value};

use crate::protocol::era::{ProtocolEra, META_SUBSCRIPTION_ID_KEY};
use crate::protocol::resources::{resource_required_toolset, validate_resource_id};
use crate::protocol::resources_policy::{
    is_resource_policy_visible, policy_denied_resource_err, resource_mapped_tool,
};
use crate::tools::ToolToolset;

pub const MAX_URIS_PER_SUBSCRIPTION: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SubscribableTarget {
    DocumentCollection,
    ProposalCollection,
    CatalogSummary,
    Samples,
    Models,
    DocumentResource { doc_id: String },
    ProposalResource { proposal_id: String },
}

#[derive(Debug, Clone)]
pub(crate) struct ModernListenSpec {
    pub targets: Vec<(String, SubscribableTarget)>,
    pub notify_tools_list_changed: bool,
    pub notify_prompts_list_changed: bool,
    pub notify_resources_list_changed: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct WalSnapshot {
    pub docs: BTreeMap<String, (u64, String)>,
    pub proposals: BTreeMap<String, (String, u64, String)>,
}

pub(crate) struct SnapshotDelta {
    pub changed_docs: BTreeSet<String>,
    pub doc_list_changed: bool,
    pub changed_proposals: BTreeMap<String, String>,
    pub proposal_list_changed: bool,
}

impl SnapshotDelta {
    pub fn is_empty(&self) -> bool {
        self.changed_docs.is_empty()
            && !self.doc_list_changed
            && self.changed_proposals.is_empty()
            && !self.proposal_list_changed
    }
}

pub(crate) fn compute_delta(prev: &WalSnapshot, next: &WalSnapshot) -> SnapshotDelta {
    let mut changed_docs = BTreeSet::new();
    let mut doc_list_changed = false;
    for (id, meta) in &next.docs {
        match prev.docs.get(id) {
            None => {
                doc_list_changed = true;
                changed_docs.insert(id.clone());
            }
            Some(old_meta) if old_meta != meta => {
                changed_docs.insert(id.clone());
            }
            _ => {}
        }
    }
    for old_id in prev.docs.keys() {
        if !next.docs.contains_key(old_id) {
            doc_list_changed = true;
            changed_docs.insert(old_id.clone());
        }
    }

    let mut changed_proposals = BTreeMap::new();
    let mut proposal_list_changed = false;
    for (pid, pmeta) in &next.proposals {
        match prev.proposals.get(pid) {
            None => {
                proposal_list_changed = true;
                changed_proposals.insert(pid.clone(), pmeta.0.clone());
            }
            Some(old_meta) if old_meta != pmeta => {
                changed_proposals.insert(pid.clone(), pmeta.0.clone());
            }
            _ => {}
        }
    }
    for (old_pid, old_meta) in &prev.proposals {
        if !next.proposals.contains_key(old_pid) {
            proposal_list_changed = true;
            changed_proposals.insert(old_pid.clone(), old_meta.0.clone());
        }
    }

    SnapshotDelta {
        changed_docs,
        doc_list_changed,
        changed_proposals,
        proposal_list_changed,
    }
}

pub(crate) fn collect_matching_notifications(
    era: ProtocolEra,
    req_id: &Value,
    targets: &[(String, SubscribableTarget)],
    notify_updated: bool,
    notify_list_changed: bool,
    lifecycle_enabled: bool,
    delta: &SnapshotDelta,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut emitted_uris = BTreeSet::new();

    if notify_list_changed
        && (delta.doc_list_changed || (lifecycle_enabled && delta.proposal_list_changed))
    {
        out.push(format_list_changed(era, req_id));
    }

    if !notify_updated {
        return out;
    }

    for (raw_uri, target) in targets {
        match target {
            SubscribableTarget::DocumentCollection => {
                if !delta.changed_docs.is_empty() && emitted_uris.insert(raw_uri.clone()) {
                    out.push(format_resource_updated(era, req_id, raw_uri));
                }
            }
            SubscribableTarget::ProposalCollection => {
                if !delta.changed_proposals.is_empty() && emitted_uris.insert(raw_uri.clone()) {
                    out.push(format_resource_updated(era, req_id, raw_uri));
                }
            }
            SubscribableTarget::DocumentResource { doc_id } => {
                if delta.changed_docs.contains(doc_id) && emitted_uris.insert(raw_uri.clone()) {
                    out.push(format_resource_updated(era, req_id, raw_uri));
                }
            }
            SubscribableTarget::ProposalResource { proposal_id } => {
                if delta.changed_proposals.contains_key(proposal_id)
                    && emitted_uris.insert(raw_uri.clone())
                {
                    out.push(format_resource_updated(era, req_id, raw_uri));
                }
            }
            SubscribableTarget::CatalogSummary
            | SubscribableTarget::Samples
            | SubscribableTarget::Models => {}
        }
    }
    out
}

pub(crate) fn format_resource_updated(era: ProtocolEra, req_id: &Value, uri: &str) -> String {
    match era {
        ProtocolEra::Modern20260728 => json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/updated",
            "params": {
                "uri": uri,
                "_meta": { META_SUBSCRIPTION_ID_KEY: req_id }
            }
        })
        .to_string(),
        ProtocolEra::Legacy20250326 | ProtocolEra::Initialize20250618 => json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/updated",
            "params": { "uri": uri }
        })
        .to_string(),
    }
}

pub(crate) fn format_tools_list_changed(req_id: &Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/tools/list_changed",
        "params": {
            "_meta": { META_SUBSCRIPTION_ID_KEY: req_id }
        }
    })
    .to_string()
}

pub(crate) fn format_list_changed(era: ProtocolEra, req_id: &Value) -> String {
    match era {
        ProtocolEra::Modern20260728 => json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/list_changed",
            "params": {
                "_meta": { META_SUBSCRIPTION_ID_KEY: req_id }
            }
        })
        .to_string(),
        ProtocolEra::Legacy20250326 | ProtocolEra::Initialize20250618 => json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/list_changed",
            "params": {}
        })
        .to_string(),
    }
}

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

    // Server intersects requested filter with supported notification types.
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

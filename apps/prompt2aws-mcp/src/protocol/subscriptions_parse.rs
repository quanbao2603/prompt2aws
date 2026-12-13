//! Subscription URI validation, filter parsing, and WAL delta matching (`M3-1`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::protocol::era::ProtocolEra;
use crate::protocol::resources::{resource_required_toolset, validate_resource_id};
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
    pub notify_updated: bool,
    pub notify_list_changed: bool,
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
    subscription_id: &str,
    targets: &[(String, SubscribableTarget)],
    notify_updated: bool,
    notify_list_changed: bool,
    delta: &SnapshotDelta,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut emitted_uris = BTreeSet::new();
    let mut list_changed_fired = false;

    for (raw_uri, target) in targets {
        match target {
            SubscribableTarget::DocumentCollection => {
                if notify_list_changed && delta.doc_list_changed && !list_changed_fired {
                    list_changed_fired = true;
                    out.push(format_list_changed(era, subscription_id));
                }
                if notify_updated
                    && !delta.changed_docs.is_empty()
                    && emitted_uris.insert(raw_uri.clone())
                {
                    out.push(format_resource_updated(era, subscription_id, raw_uri));
                }
            }
            SubscribableTarget::ProposalCollection => {
                if notify_list_changed && delta.proposal_list_changed && !list_changed_fired {
                    list_changed_fired = true;
                    out.push(format_list_changed(era, subscription_id));
                }
                if notify_updated
                    && !delta.changed_proposals.is_empty()
                    && emitted_uris.insert(raw_uri.clone())
                {
                    out.push(format_resource_updated(era, subscription_id, raw_uri));
                }
            }
            SubscribableTarget::DocumentResource { doc_id } => {
                let doc_hit = delta.changed_docs.contains(doc_id)
                    || delta.changed_proposals.values().any(|d| d == doc_id);
                if doc_hit && notify_updated && emitted_uris.insert(raw_uri.clone()) {
                    out.push(format_resource_updated(era, subscription_id, raw_uri));
                }
            }
            SubscribableTarget::ProposalResource { proposal_id } => {
                if delta.changed_proposals.contains_key(proposal_id)
                    && notify_updated
                    && emitted_uris.insert(raw_uri.clone())
                {
                    out.push(format_resource_updated(era, subscription_id, raw_uri));
                }
            }
            SubscribableTarget::CatalogSummary
            | SubscribableTarget::Samples
            | SubscribableTarget::Models => {}
        }
    }
    out
}

fn format_resource_updated(era: ProtocolEra, sub_id: &str, uri: &str) -> String {
    match era {
        ProtocolEra::Modern20260728 => json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/updated",
            "params": { "subscriptionId": sub_id, "uri": uri }
        })
        .to_string(),
        ProtocolEra::Legacy20250326 => json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/updated",
            "params": { "uri": uri }
        })
        .to_string(),
    }
}

fn format_list_changed(era: ProtocolEra, sub_id: &str) -> String {
    match era {
        ProtocolEra::Modern20260728 => json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/list_changed",
            "params": { "subscriptionId": sub_id }
        })
        .to_string(),
        ProtocolEra::Legacy20250326 => json!({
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
    let filter_obj = params.get("filter").and_then(Value::as_object);
    let mut raw_uris = Vec::new();
    if let Some(u) = params
        .get("uri")
        .or_else(|| filter_obj.and_then(|f| f.get("uri")))
    {
        let s = u
            .as_str()
            .ok_or_else(|| (-32602, "invalid 'uri': expected string".to_string()))?;
        raw_uris.push(s.to_string());
    }
    if let Some(arr_val) = params
        .get("uris")
        .or_else(|| filter_obj.and_then(|f| f.get("uris")))
    {
        let arr = arr_val
            .as_array()
            .ok_or_else(|| (-32602, "invalid 'uris': expected string array".to_string()))?;
        for item in arr {
            let s = item
                .as_str()
                .ok_or_else(|| (-32602, "invalid 'uris' entry: expected string".to_string()))?;
            raw_uris.push(s.to_string());
        }
    }

    let (notify_updated, notify_list_changed) = parse_notification_types(params, filter_obj)?;
    if raw_uris.is_empty() {
        if notify_list_changed && !notify_updated {
            raw_uris.push("p2a://documents".to_string());
            raw_uris.push("p2a://proposals".to_string());
        } else {
            return Err((
                -32602,
                "subscriptions/listen requires 'uri' or non-empty 'uris'".to_string(),
            ));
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
        notify_updated,
        notify_list_changed,
    })
}

fn parse_notification_types(
    params: &Value,
    filter_obj: Option<&serde_json::Map<String, Value>>,
) -> Result<(bool, bool), (i32, String)> {
    let raw_types = params
        .get("notificationTypes")
        .or_else(|| params.get("types"))
        .or_else(|| filter_obj.and_then(|f| f.get("notificationTypes")));
    let Some(val) = raw_types else {
        return Ok((true, false));
    };
    let arr = val.as_array().ok_or_else(|| {
        (
            -32602,
            "invalid 'notificationTypes': expected string array".to_string(),
        )
    })?;
    if arr.is_empty() {
        return Err((
            -32602,
            "invalid 'notificationTypes': must not be empty".to_string(),
        ));
    }
    let mut updated = false;
    let mut list_changed = false;
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            (
                -32602,
                "invalid notificationTypes entry: expected string".to_string(),
            )
        })?;
        match s.trim() {
            "notifications/resources/updated" | "resources/updated" => updated = true,
            "notifications/resources/list_changed" | "resources/list_changed" => {
                list_changed = true
            }
            other => {
                return Err((
                    -32602,
                    format!("unsupported subscription notificationType '{other}'"),
                ));
            }
        }
    }
    Ok((updated, list_changed))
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

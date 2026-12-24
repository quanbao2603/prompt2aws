//! Subscription entry types, notification formatting, and delta matching (`M3-1`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify};

use crate::era::{
    ProtocolEra, MAX_SUBSCRIPTIONS_PER_OWNER, MAX_TOTAL_SUBSCRIPTIONS, META_SUBSCRIPTION_ID_KEY,
};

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
pub struct WalSnapshot {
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

    pub(crate) fn empty() -> Self {
        Self {
            changed_docs: Default::default(),
            doc_list_changed: false,
            changed_proposals: Default::default(),
            proposal_list_changed: false,
        }
    }
}

pub(crate) struct SubscriptionEntry {
    pub(crate) request_id: Value,
    pub(crate) era: ProtocolEra,
    pub(crate) owner_key: String,
    pub(crate) targets: Vec<(String, SubscribableTarget)>,
    pub(crate) notify_updated: bool,
    pub(crate) notify_list_changed: bool,
    pub(crate) notify_tools_list_changed: bool,
    pub(crate) lifecycle_enabled: bool,
    pub(crate) pending_coalesced_uris: BTreeSet<String>,
    pub(crate) pending_coalesced_list_changed: bool,
    pub(crate) pending_coalesced_tools_list_changed: bool,
    pub(crate) dirty_resync_pending: bool,
    pub(crate) overflow_strikes: u8,
    pub(crate) tx: mpsc::Sender<String>,
    pub(crate) _keepalive_rx: Option<mpsc::Receiver<String>>,
    pub(crate) cancel_notify: Arc<Notify>,
}

use std::sync::Arc;

pub(crate) fn check_subscription_capacity(
    entries: &BTreeMap<String, SubscriptionEntry>,
    owner_key: &str,
    existing_key: Option<&str>,
) -> Result<(), (i32, String)> {
    if existing_key.is_some_and(|k| entries.contains_key(k)) {
        return Ok(());
    }
    if entries.len() >= MAX_TOTAL_SUBSCRIPTIONS {
        return Err((
            -32000,
            format!(
                "SUBSCRIPTION_LIMIT_EXCEEDED: max {MAX_TOTAL_SUBSCRIPTIONS} active subscriptions"
            ),
        ));
    }
    let owner_count = entries
        .values()
        .filter(|e| e.owner_key == owner_key)
        .count();
    if owner_count >= MAX_SUBSCRIPTIONS_PER_OWNER {
        return Err((
            -32000,
            format!(
                "SUBSCRIPTION_LIMIT_EXCEEDED: max {MAX_SUBSCRIPTIONS_PER_OWNER} subscriptions per client"
            ),
        ));
    }
    Ok(())
}

pub(crate) fn build_ack_frame(req_id: &Value, spec: &ModernListenSpec) -> String {
    let mut notifs = serde_json::Map::new();
    if spec.notify_tools_list_changed {
        notifs.insert("toolsListChanged".to_string(), json!(true));
    }
    if spec.notify_prompts_list_changed {
        notifs.insert("promptsListChanged".to_string(), json!(true));
    }
    if spec.notify_resources_list_changed {
        notifs.insert("resourcesListChanged".to_string(), json!(true));
    }
    if !spec.targets.is_empty() {
        let uris_out: Vec<&str> = spec.targets.iter().map(|(u, _)| u.as_str()).collect();
        notifs.insert("resourceSubscriptions".to_string(), json!(uris_out));
    }
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/subscriptions/acknowledged",
        "params": {
            "notifications": Value::Object(notifs),
            "_meta": {
                META_SUBSCRIPTION_ID_KEY: req_id
            }
        }
    })
    .to_string()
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

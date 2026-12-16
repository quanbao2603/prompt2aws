//! Accumulator context and bounded collection helpers for AWS discovery responses.

use std::collections::BTreeSet;

use p2a_ports::{DiscoveredRelation, DiscoveredResource};
use serde_json::Value;

/// Stateful bounded accumulator collecting discovered AWS resources, relations, and
/// public-subnet routing hints across paginated discoverer pages.
pub(super) struct ExtractionAccumulator<'a> {
    pub region: &'a str,
    pub public_subnets: BTreeSet<String>,
    pub resources: Vec<DiscoveredResource>,
    pub relations: Vec<DiscoveredRelation>,
    pub cap: usize,
    pub truncated: bool,
}

impl<'a> ExtractionAccumulator<'a> {
    pub(super) fn new(region: &'a str, cap: usize) -> Self {
        Self {
            region,
            public_subnets: BTreeSet::new(),
            resources: Vec::new(),
            relations: Vec::new(),
            cap,
            truncated: false,
        }
    }

    pub(super) fn push_resource(&mut self, res: DiscoveredResource) {
        if self.resources.len() >= self.cap {
            self.truncated = true;
        } else {
            self.resources.push(res);
        }
    }

    pub(super) fn has_load_balancers(&self) -> bool {
        self.resources.iter().any(|r| r.resource_kind == "alb")
    }
}

pub(super) fn str_field<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for &key in keys {
        if let Some(s) = val
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(s);
        }
    }
    None
}

pub(super) fn array_at<'a>(val: &'a Value, paths: &[&[&str]]) -> Option<&'a Vec<Value>> {
    for path in paths {
        let mut cur = val;
        let mut ok = true;
        for &seg in *path {
            let Some(next) = cur.get(seg) else {
                ok = false;
                break;
            };
            cur = next;
        }
        if ok {
            if let Some(arr) = cur.as_array() {
                return Some(arr);
            }
        }
    }
    None
}

pub(super) fn values_at<'a>(val: &'a Value, paths: &[&[&str]]) -> Vec<&'a Value> {
    for path in paths {
        let mut cur = val;
        let mut ok = true;
        for &seg in *path {
            let Some(next) = cur.get(seg) else {
                ok = false;
                break;
            };
            cur = next;
        }
        if ok {
            if let Some(arr) = cur.as_array() {
                return arr.iter().collect();
            }
            if cur.is_object() {
                return vec![cur];
            }
        }
    }
    Vec::new()
}

pub(super) fn extract_tag_name(val: &Value) -> Option<String> {
    let tags = array_at(val, &[&["Tags"], &["tagSet", "item"]])?;
    tags.iter().find_map(|t| {
        if str_field(t, &["Key", "key"]) == Some("Name") {
            str_field(t, &["Value", "value"]).map(str::to_string)
        } else {
            None
        }
    })
}

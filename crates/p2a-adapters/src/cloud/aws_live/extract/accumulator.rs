//! Accumulator context and bounded collection helpers for AWS discovery responses.

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{DiscoveredRelation, DiscoveredResource};
use serde_json::{json, Value};

/// Stateful bounded accumulator collecting discovered AWS resources, relations, and
/// public-subnet routing hints across paginated discoverer pages.
pub(crate) struct ExtractionAccumulator<'a> {
    pub region: &'a str,
    pub public_subnets: BTreeSet<String>,
    pub resources: Vec<DiscoveredResource>,
    pub relations: Vec<DiscoveredRelation>,
    pub cap: usize,
    pub truncated: bool,
}

impl<'a> ExtractionAccumulator<'a> {
    pub(crate) fn new(region: &'a str, cap: usize) -> Self {
        Self {
            region,
            public_subnets: BTreeSet::new(),
            resources: Vec::new(),
            relations: Vec::new(),
            cap,
            truncated: false,
        }
    }

    pub(crate) fn push_resource(&mut self, res: DiscoveredResource) {
        if self.resources.len() >= self.cap {
            self.truncated = true;
        } else {
            self.resources.push(res);
        }
    }

    pub(crate) fn push_ext(
        &mut self,
        id: String,
        arn: Option<String>,
        kind_spec: (&str, &str, &str),
        name: String,
        attributes: BTreeMap<String, Value>,
    ) {
        self.push_ext_in_region(id, arn, kind_spec, name, self.region, attributes);
    }

    pub(crate) fn push_ext_in_region(
        &mut self,
        id: String,
        arn: Option<String>,
        kind_spec: (&str, &str, &str),
        name: String,
        region: &str,
        attributes: BTreeMap<String, Value>,
    ) {
        self.push_resource(
            DiscoveredResource {
                resource_id: id,
                arn,
                resource_kind: kind_spec.0.to_string(),
                catalog_entry_id: None,
                name,
                region: region.to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes,
            }
            .with_cloud_resource_kind(kind_spec.1, kind_spec.2),
        );
    }

    pub(crate) fn has_load_balancers(&self) -> bool {
        self.resources.iter().any(|r| r.resource_kind == "alb")
    }
}

pub(super) fn str_field<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for &key in keys {
        if let Some(s) = val
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s);
        }
    }
    None
}

/// Parses an explicit boolean attribute from AWS JSON (`Bool`) or AWS XML (`"true"`/`"false"`).
pub(super) fn bool_field(val: &Value, keys: &[&str]) -> Option<bool> {
    for &key in keys {
        let Some(v) = val.get(key) else {
            continue;
        };
        if let Some(b) = v.as_bool() {
            return Some(b);
        }
        if let Some(s) = v.as_str().map(str::trim) {
            if s.eq_ignore_ascii_case("true") {
                return Some(true);
            }
            if s.eq_ignore_ascii_case("false") {
                return Some(false);
            }
        }
    }
    None
}

/// Parses an explicit unsigned integer from AWS JSON (`Number`) or AWS XML (`String`).
pub(super) fn u64_field(val: &Value, keys: &[&str]) -> Option<u64> {
    for &key in keys {
        let Some(v) = val.get(key) else {
            continue;
        };
        if let Some(n) = v.as_u64() {
            return Some(n);
        }
        if let Some(n) = v.as_str().and_then(|s| s.trim().parse::<u64>().ok()) {
            return Some(n);
        }
    }
    None
}

/// Parses an explicit finite `f64` from AWS JSON (`Number`) or AWS XML (`String`).
pub(super) fn f64_field(val: &Value, keys: &[&str]) -> Option<f64> {
    for &key in keys {
        let Some(v) = val.get(key) else {
            continue;
        };
        if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
            return Some(n);
        }
        if let Some(n) = v
            .as_str()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite())
        {
            return Some(n);
        }
    }
    None
}

pub(super) fn insert_bool_attr(attrs: &mut BTreeMap<String, Value>, key: &str, val: Option<bool>) {
    if let Some(b) = val {
        attrs.insert(key.to_string(), json!(b));
    }
}

pub(super) fn insert_u64_attr(attrs: &mut BTreeMap<String, Value>, key: &str, val: Option<u64>) {
    if let Some(n) = val {
        attrs.insert(key.to_string(), json!(n));
    }
}

pub(super) fn insert_str_attr(attrs: &mut BTreeMap<String, Value>, key: &str, val: Option<&str>) {
    if let Some(s) = val.map(str::trim).filter(|s| !s.is_empty()) {
        attrs.insert(key.to_string(), json!(s));
    }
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

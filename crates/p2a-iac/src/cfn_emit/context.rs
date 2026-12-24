//! Shared CloudFormation emission context and Resource wrapper.

use crate::types::IacWarning;
use p2a_schema::ArchitecturePage;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
pub(super) struct CfnExtraCtx<'a> {
    pub(super) page: &'a ArchitecturePage,
    pub(super) node_tf_type: &'a BTreeMap<String, String>,
    pub(super) elem_to_logical: &'a BTreeMap<String, String>,
    pub(super) used_ids: &'a mut BTreeSet<String>,
    pub(super) resources: &'a mut Map<String, Value>,
    pub(super) mapped_resources: &'a mut Vec<String>,
    pub(super) warnings: &'a mut Vec<IacWarning>,
}

pub(super) fn wrap_cfn_resource(
    cfn_type: &str,
    props: Map<String, Value>,
    deps: Option<&BTreeSet<String>>,
) -> Value {
    let mut obj = Map::new();
    obj.insert("Type".to_string(), Value::String(cfn_type.to_string()));
    if let Some(d) = deps.filter(|s| !s.is_empty()) {
        obj.insert(
            "DependsOn".to_string(),
            Value::Array(d.iter().cloned().map(Value::String).collect()),
        );
    }
    obj.insert("Properties".to_string(), Value::Object(props));
    Value::Object(obj)
}

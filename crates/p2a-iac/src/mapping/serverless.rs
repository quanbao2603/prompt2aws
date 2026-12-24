use crate::descriptors::{descriptor, AwsResourceKey};
use p2a_schema::model::Node;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SsmParamType {
    String,
    StringList,
    SecureString,
    Other(String),
}

impl SsmParamType {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::String => "String",
            Self::StringList => "StringList",
            Self::SecureString => "SecureString",
            Self::Other(s) => s.as_str(),
        }
    }
}

pub(crate) fn resolve_ssm_param_type(node: &Node) -> SsmParamType {
    let explicit = node
        .iac
        .as_ref()
        .and_then(|s| s.custom_args.get("type"))
        .and_then(Value::as_str)
        .or_else(|| node.metadata.get("parameter_type").and_then(Value::as_str))
        .or_else(|| node.metadata.get("type").and_then(Value::as_str))
        .or_else(|| node.metadata.get("Type").and_then(Value::as_str));
    if let Some(raw) = explicit {
        return parse_ssm_type(raw);
    }
    let hay = format!(
        "{} {} {}",
        node.id.to_ascii_lowercase(),
        node.label.to_ascii_lowercase(),
        node.subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    );
    if hay.contains("securestring")
        || hay.contains("secure_string")
        || hay.contains("secure string")
    {
        SsmParamType::SecureString
    } else if hay.contains("stringlist")
        || hay.contains("string_list")
        || hay.contains("string list")
    {
        SsmParamType::StringList
    } else {
        SsmParamType::String
    }
}

fn parse_ssm_type(raw: &str) -> SsmParamType {
    match raw.trim().to_ascii_lowercase().as_str() {
        "securestring" | "secure_string" => SsmParamType::SecureString,
        "stringlist" | "string_list" => SsmParamType::StringList,
        "string" => SsmParamType::String,
        _ => SsmParamType::Other(raw.trim().to_string()),
    }
}

pub(crate) fn is_bedrock_target_node(node: &Node) -> bool {
    if let Some(icon) = node.icon_ref.as_ref() {
        let ns = icon.namespace.to_ascii_lowercase();
        let id = icon.icon_id.to_ascii_lowercase();
        if ns.contains("bedrock") || id.contains("bedrock") {
            return true;
        }
    }
    if let Some(cref) = node.catalog_ref.as_ref() {
        let slug = cref.slug.to_ascii_lowercase();
        let entry = cref.entry_id.to_ascii_lowercase();
        if (slug.contains("bedrock") || entry.contains("bedrock"))
            && !slug.contains("custom-model")
            && !slug.contains("custom_model")
        {
            return true;
        }
    }
    false
}

/// Refines overloaded curated mappings (EventBridge Bus vs Rule, CloudWatch LogGroup vs Alarm)
/// using structured metadata/custom_args and explicit naming evidence without guessing blindly.
pub(crate) fn refine_serverless_tf_type(node: &Node, base: Option<String>) -> Option<String> {
    let base_type = base?;
    let event_bus_tf = descriptor(AwsResourceKey::EventBus).tf_type;
    let event_rule_tf = descriptor(AwsResourceKey::EventRule).tf_type;
    let log_group_tf = descriptor(AwsResourceKey::LogGroup).tf_type;
    let alarm_tf = descriptor(AwsResourceKey::MetricAlarm).tf_type;
    if base_type == event_bus_tf {
        if is_event_bus_explicit(node) {
            Some(event_bus_tf.to_string())
        } else if is_event_rule_evidenced(node) {
            Some(event_rule_tf.to_string())
        } else {
            Some(base_type)
        }
    } else if base_type == log_group_tf {
        if is_metric_alarm_evidenced(node) && !is_log_group_explicit(node) {
            Some(alarm_tf.to_string())
        } else {
            Some(base_type)
        }
    } else {
        Some(base_type)
    }
}

fn has_arg_or_meta(node: &Node, key: &str) -> bool {
    node.iac
        .as_ref()
        .is_some_and(|s| s.custom_args.contains_key(key))
        || node.metadata.contains_key(key)
}

fn node_haystack(node: &Node) -> String {
    format!(
        "{} {} {}",
        node.id.to_ascii_lowercase(),
        node.label.to_ascii_lowercase(),
        node.subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    )
}

fn contains_word(hay: &str, word: &str) -> bool {
    hay.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == word)
}

fn is_event_bus_explicit(node: &Node) -> bool {
    let hay = node_haystack(node);
    (contains_word(&hay, "bus") || contains_word(&hay, "eventbus"))
        && !has_arg_or_meta(node, "event_pattern")
        && !has_arg_or_meta(node, "schedule_expression")
        && !has_arg_or_meta(node, "targets")
}

fn is_event_rule_evidenced(node: &Node) -> bool {
    if has_arg_or_meta(node, "event_pattern")
        || has_arg_or_meta(node, "schedule_expression")
        || has_arg_or_meta(node, "targets")
        || has_arg_or_meta(node, "EventPattern")
        || has_arg_or_meta(node, "ScheduleExpression")
    {
        return true;
    }
    let hay = node_haystack(node);
    contains_word(&hay, "rule") || contains_word(&hay, "rules")
}

fn is_log_group_explicit(node: &Node) -> bool {
    if has_arg_or_meta(node, "retention_in_days")
        || has_arg_or_meta(node, "RetentionInDays")
        || has_arg_or_meta(node, "log_group_name")
        || has_arg_or_meta(node, "LogGroupName")
    {
        return true;
    }
    let hay = node_haystack(node);
    contains_word(&hay, "logs")
        || hay.contains("log_group")
        || hay.contains("log group")
        || node
            .subtitle
            .as_deref()
            .is_some_and(|s| s.trim().starts_with("/aws/"))
}

fn is_metric_alarm_evidenced(node: &Node) -> bool {
    if has_arg_or_meta(node, "metric_name")
        || has_arg_or_meta(node, "MetricName")
        || has_arg_or_meta(node, "comparison_operator")
        || has_arg_or_meta(node, "ComparisonOperator")
        || has_arg_or_meta(node, "threshold")
        || has_arg_or_meta(node, "Threshold")
        || has_arg_or_meta(node, "dimensions")
        || has_arg_or_meta(node, "Dimensions")
    {
        return true;
    }
    let hay = node_haystack(node);
    contains_word(&hay, "alarm") || contains_word(&hay, "alarms")
}

use std::collections::BTreeSet;
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Node};
use serde_json::Value;

use super::serverless_observability::{node_str_arg, node_val_arg};
use super::{escape_hcl, hcl_ident, json_to_hcl_literal, MainTfEmitter};
use crate::hygiene::redact_untrusted_text;
use crate::types::IacWarning;

impl MainTfEmitter {
    pub(super) fn emit_event_rule(
        &mut self,
        page: &ArchitecturePage,
        ident: &str,
        node: &Node,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) {
        skip_args.extend([
            "name",
            "description",
            "event_bus_name",
            "event_pattern",
            "schedule_expression",
            "targets",
        ]);
        let name = node_str_arg(node, &["name", "rule_name"])
            .map(|s| format!("\"{}\"", escape_hcl(&redact_untrusted_text(&s))))
            .unwrap_or_else(|| format!("\"${{var.project_name}}-{ident}\""));
        let _ = writeln!(self.main_tf, "  name = {name}");

        if let Some(desc) = node_str_arg(node, &["description"]) {
            let _ = writeln!(
                self.main_tf,
                "  description = \"{}\"",
                escape_hcl(&redact_untrusted_text(&desc))
            );
        }
        if let Some(bus) = node_str_arg(node, &["event_bus_name", "EventBusName"]) {
            let _ = writeln!(
                self.main_tf,
                "  event_bus_name = \"{}\"",
                escape_hcl(&redact_untrusted_text(&bus))
            );
        }
        let sched = node_str_arg(node, &["schedule_expression", "ScheduleExpression"]);
        if let Some(ref s) = sched {
            let _ = writeln!(
                self.main_tf,
                "  schedule_expression = \"{}\"",
                escape_hcl(&redact_untrusted_text(s))
            );
        }

        if let Some(pat) = node_val_arg(node, &["event_pattern", "EventPattern"]) {
            if pat.is_object() {
                let _ = writeln!(
                    self.main_tf,
                    "  event_pattern = jsonencode({})",
                    json_to_hcl_literal(&pat)
                );
            } else if let Some(s) = pat.as_str() {
                let _ = writeln!(
                    self.main_tf,
                    "  event_pattern = \"{}\"",
                    escape_hcl(&redact_untrusted_text(s))
                );
            }
        } else if has_alarm_trigger_evidence(page, node) {
            let _ = writeln!(
                self.main_tf,
                "  event_pattern = jsonencode({{ source = [\"aws.cloudwatch\"], \"detail-type\" = [\"CloudWatch Alarm State Change\"], detail = {{ state = {{ value = [\"ALARM\"] }} }} }})"
            );
        } else if sched.is_none() {
            let _ = writeln!(
                self.main_tf,
                "  # Specify event_pattern or schedule_expression before `terraform apply`"
            );
            self.warnings.push(IacWarning {
                code: "IAC_INCOMPLETE_EVENT_RULE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "EventBridge rule '{}' has no explicit event_pattern or schedule_expression",
                    node.id
                ),
            });
        }

        self.emit_event_rule_targets(page, ident, node, companion_hcl);
    }

    fn emit_event_rule_targets(
        &mut self,
        page: &ArchitecturePage,
        rule_ident: &str,
        rule_node: &Node,
        companion_hcl: &mut String,
    ) {
        let meta_targets = rule_node.metadata.get("targets").and_then(Value::as_array);
        let mut emitted_any = false;
        for edge in &page.topology.edges {
            if edge.from != rule_node.id {
                continue;
            }
            let Some(target_addr) = self.tf_ref_by_element.get(&edge.to).cloned() else {
                continue;
            };
            let target_ident = hcl_ident(&edge.to);
            let res_ident = format!("{rule_ident}_to_{target_ident}");
            let matched_meta = meta_targets.and_then(|arr| {
                arr.iter().find(|t| {
                    t.get("id")
                        .or_else(|| t.get("Id"))
                        .or_else(|| t.get("target_id"))
                        .and_then(Value::as_str)
                        .is_some_and(|tid| tid == edge.to || tid == target_ident)
                })
            });
            let target_id = matched_meta
                .and_then(|t| {
                    t.get("target_id")
                        .or_else(|| t.get("Id"))
                        .and_then(Value::as_str)
                })
                .unwrap_or(&target_ident);
            let _ = writeln!(
                companion_hcl,
                "resource \"aws_cloudwatch_event_target\" \"{res_ident}\" {{\n  rule      = aws_cloudwatch_event_rule.{rule_ident}.name\n  target_id = \"{}\"\n  arn       = {target_addr}.arn",
                escape_hcl(target_id)
            );
            emit_target_retry_and_dlq(companion_hcl, rule_node, matched_meta);
            let _ = writeln!(companion_hcl, "}}\n");
            self.mapped_resources
                .push(format!("aws_cloudwatch_event_target.{res_ident}"));
            emitted_any = true;
        }
        if !emitted_any {
            if let Some(arr) = meta_targets {
                for (idx, item) in arr.iter().enumerate() {
                    let Some(arn) = item
                        .get("arn")
                        .or_else(|| item.get("Arn"))
                        .and_then(Value::as_str)
                    else {
                        continue;
                    };
                    let tid = item
                        .get("target_id")
                        .or_else(|| item.get("Id"))
                        .and_then(Value::as_str)
                        .map(hcl_ident)
                        .unwrap_or_else(|| format!("target_{}", idx + 1));
                    let res_ident = format!("{rule_ident}_{tid}");
                    let _ = writeln!(
                        companion_hcl,
                        "resource \"aws_cloudwatch_event_target\" \"{res_ident}\" {{\n  rule      = aws_cloudwatch_event_rule.{rule_ident}.name\n  target_id = \"{tid}\"\n  arn       = \"{}\"",
                        escape_hcl(&redact_untrusted_text(arn))
                    );
                    emit_target_retry_and_dlq(companion_hcl, rule_node, Some(item));
                    let _ = writeln!(companion_hcl, "}}\n");
                    self.mapped_resources
                        .push(format!("aws_cloudwatch_event_target.{res_ident}"));
                }
            }
        }
    }
}

fn emit_target_retry_and_dlq(out: &mut String, rule_node: &Node, target_meta: Option<&Value>) {
    let max_age = target_meta
        .and_then(|t| t.get("retry_policy").or_else(|| t.get("RetryPolicy")))
        .and_then(|rp| {
            rp.get("maximum_event_age_in_seconds")
                .or_else(|| rp.get("MaximumEventAgeInSeconds"))
        })
        .and_then(Value::as_u64)
        .or_else(|| {
            node_val_arg(rule_node, &["maximum_event_age_in_seconds"]).and_then(|v| v.as_u64())
        });
    let max_retries = target_meta
        .and_then(|t| t.get("retry_policy").or_else(|| t.get("RetryPolicy")))
        .and_then(|rp| {
            rp.get("maximum_retry_attempts")
                .or_else(|| rp.get("MaximumRetryAttempts"))
        })
        .and_then(Value::as_u64)
        .or_else(|| node_val_arg(rule_node, &["maximum_retry_attempts"]).and_then(|v| v.as_u64()));
    if max_age.is_some() || max_retries.is_some() {
        let _ = writeln!(out, "  retry_policy {{");
        if let Some(age) = max_age {
            let _ = writeln!(out, "    maximum_event_age_in_seconds = {age}");
        }
        if let Some(ret) = max_retries {
            let _ = writeln!(out, "    maximum_retry_attempts       = {ret}");
        }
        let _ = writeln!(out, "  }}");
    }
    let dlq_arn = target_meta
        .and_then(|t| {
            t.get("dead_letter_config")
                .or_else(|| t.get("DeadLetterConfig"))
        })
        .and_then(|d| d.get("arn").or_else(|| d.get("Arn")))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| node_str_arg(rule_node, &["dlq_arn", "dead_letter_arn"]));
    if let Some(arn) = dlq_arn {
        let _ = writeln!(
            out,
            "  dead_letter_config {{\n    arn = \"{}\"\n  }}",
            escape_hcl(&redact_untrusted_text(&arn))
        );
    }
}

fn has_alarm_trigger_evidence(page: &ArchitecturePage, rule_node: &Node) -> bool {
    let text = format!(
        "{} {}",
        rule_node.label.to_ascii_lowercase(),
        rule_node
            .subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    );
    if text.contains("alarm") {
        return true;
    }
    page.topology.edges.iter().any(|e| {
        e.to == rule_node.id
            && (e
                .label
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .contains("alarm")
                || e.description
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .contains("alarm"))
    })
}

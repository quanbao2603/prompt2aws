use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Node};

use super::context::HclResourceCtx;
use super::{escape_hcl, json_to_hcl_literal, MainTfEmitter};
use crate::checks::redact_untrusted_text;
use crate::descriptors::{descriptor, AwsResourceKey, HclResourceTemplate};
use crate::mapping::{resolve_ssm_param_type, SsmParamType};
use crate::model_helpers::{find_alarm_lambda_ref, node_str_arg_raw, node_val_arg, PeerLookup};
use crate::types::IacWarning;

impl MainTfEmitter {
    pub(super) fn emit_serverless_body(
        &mut self,
        ctx: &HclResourceCtx<'_>,
        tmpl: HclResourceTemplate,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) -> bool {
        let HclResourceCtx {
            page,
            node_tf_type,
            ident,
            node,
            ..
        } = *ctx;
        match tmpl {
            HclResourceTemplate::EventRule => {
                self.emit_event_rule(page, ident, node, companion_hcl, skip_args);
                true
            }
            HclResourceTemplate::MetricAlarm => {
                self.emit_metric_alarm(page, node_tf_type, ident, node, skip_args);
                true
            }
            HclResourceTemplate::LogGroup => {
                self.emit_log_group(ident, node, skip_args);
                true
            }
            HclResourceTemplate::SsmParameter => {
                self.emit_ssm_parameter(ident, node, skip_args);
                true
            }
            _ => false,
        }
    }

    fn emit_metric_alarm(
        &mut self,
        page: &ArchitecturePage,
        node_tf_type: &BTreeMap<String, String>,
        ident: &str,
        node: &Node,
        skip_args: &mut BTreeSet<&'static str>,
    ) {
        skip_args.extend([
            "alarm_name",
            "metric_name",
            "namespace",
            "statistic",
            "period",
            "evaluation_periods",
            "threshold",
            "comparison_operator",
            "treat_missing_data",
            "alarm_description",
            "dimensions",
        ]);
        let alarm_name = node_str_arg_raw(node, &["alarm_name", "AlarmName"])
            .map(|s| format!("\"{}\"", escape_hcl(&redact_untrusted_text(&s))))
            .unwrap_or_else(|| format!("\"${{var.project_name}}-{ident}\""));
        let _ = writeln!(self.main_tf, "  alarm_name = {alarm_name}");

        let mut missing = Vec::new();
        for (tf_k, cfn_k) in [
            ("comparison_operator", "ComparisonOperator"),
            ("metric_name", "MetricName"),
            ("namespace", "Namespace"),
            ("statistic", "Statistic"),
        ] {
            if let Some(v) = node_str_arg_raw(node, &[tf_k, cfn_k]) {
                let _ = writeln!(
                    self.main_tf,
                    "  {tf_k} = \"{}\"",
                    escape_hcl(&redact_untrusted_text(&v))
                );
            } else {
                missing.push(tf_k);
            }
        }
        for (tf_k, cfn_k) in [
            ("evaluation_periods", "EvaluationPeriods"),
            ("period", "Period"),
            ("threshold", "Threshold"),
        ] {
            if let Some(v) = node_val_arg(node, &[tf_k, cfn_k]).filter(|v| v.is_number()) {
                let _ = writeln!(self.main_tf, "  {tf_k} = {v}");
            } else {
                missing.push(tf_k);
            }
        }
        if let Some(tmd) = node_str_arg_raw(node, &["treat_missing_data", "TreatMissingData"]) {
            let _ = writeln!(
                self.main_tf,
                "  treat_missing_data = \"{}\"",
                escape_hcl(&redact_untrusted_text(&tmd))
            );
        }
        if let Some(desc) = node_str_arg_raw(node, &["alarm_description", "AlarmDescription"]) {
            let _ = writeln!(
                self.main_tf,
                "  alarm_description = \"{}\"",
                escape_hcl(&redact_untrusted_text(&desc))
            );
        }

        let lookup = PeerLookup {
            page,
            node_tf_type,
            ref_by_id: &self.tf_ref_by_element,
        };
        if let Some(dims) = node_val_arg(node, &["dimensions", "Dimensions"]) {
            if dims.is_object() {
                let _ = writeln!(
                    self.main_tf,
                    "  dimensions = {}",
                    json_to_hcl_literal(&dims)
                );
            }
        } else if let Some(fn_addr) = find_alarm_lambda_ref(
            &lookup,
            node,
            descriptor(AwsResourceKey::LambdaFunction).tf_type,
            descriptor(AwsResourceKey::LogGroup).tf_type,
        ) {
            let _ = writeln!(
                self.main_tf,
                "  dimensions = {{ FunctionName = {fn_addr}.function_name }}"
            );
        } else if let Some(fn_name) = node_str_arg_raw(node, &["function_name", "FunctionName"]) {
            let _ = writeln!(
                self.main_tf,
                "  dimensions = {{ FunctionName = \"{}\" }}",
                escape_hcl(&redact_untrusted_text(&fn_name))
            );
        }

        if !missing.is_empty() {
            let _ = writeln!(
                self.main_tf,
                "  # Missing input alarm fields (not fabricated): {}",
                missing.join(", ")
            );
            self.warnings.push(IacWarning {
                code: "IAC_MISSING_ALARM_CONFIG".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CloudWatch alarm '{}' omitted unprovided metric/threshold fields ({}) rather than fabricating defaults",
                    node.id,
                    missing.join(", ")
                ),
            });
        }
    }

    fn emit_log_group(&mut self, ident: &str, node: &Node, skip_args: &mut BTreeSet<&'static str>) {
        skip_args.extend(["name", "retention_in_days", "kms_key_id"]);
        let explicit_name = node_str_arg_raw(node, &["name", "log_group_name", "LogGroupName"])
            .or_else(|| {
                node.subtitle
                    .as_deref()
                    .filter(|s| s.trim().starts_with('/'))
                    .map(|s| s.trim().to_string())
            });
        let name_val = explicit_name
            .map(|s| escape_hcl(&redact_untrusted_text(&s)))
            .unwrap_or_else(|| format!("/prompt2aws/${{var.project_name}}/{ident}"));
        let _ = writeln!(self.main_tf, "  name = \"{name_val}\"");

        if let Some(days) =
            node_val_arg(node, &["retention_in_days", "RetentionInDays"]).and_then(|v| v.as_u64())
        {
            let _ = writeln!(self.main_tf, "  retention_in_days = {days}");
        } else {
            let _ = writeln!(
                self.main_tf,
                "  # retention_in_days omitted: specify explicit retention policy (never shortened silently)"
            );
            self.warnings.push(IacWarning {
                code: "IAC_LOG_RETENTION_UNSPECIFIED".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "Log group '{}' has no retention_in_days specified; omitted rather than imposing a shorter default",
                    node.id
                ),
            });
        }
        if let Some(kms) = node_str_arg_raw(node, &["kms_key_id", "KmsKeyId"]) {
            let _ = writeln!(
                self.main_tf,
                "  kms_key_id = \"{}\"",
                escape_hcl(&redact_untrusted_text(&kms))
            );
        }
    }

    fn emit_ssm_parameter(
        &mut self,
        ident: &str,
        node: &Node,
        skip_args: &mut BTreeSet<&'static str>,
    ) {
        skip_args.extend(["name", "type", "value", "key_id"]);
        let param_type = resolve_ssm_param_type(node);
        let name = node_str_arg_raw(node, &["name", "parameter_name", "Name"])
            .map(|s| escape_hcl(&redact_untrusted_text(&s)))
            .unwrap_or_else(|| format!("/prompt2aws/${{var.project_name}}/{ident}"));
        let _ = writeln!(self.main_tf, "  name  = \"{name}\"");
        let _ = writeln!(
            self.main_tf,
            "  type  = \"{}\"",
            escape_hcl(param_type.as_str())
        );
        let _ = writeln!(self.main_tf, "  value = var.{ident}_value");

        if param_type == SsmParamType::SecureString {
            if let Some(key_id) = node_str_arg_raw(node, &["key_id", "kms_key_id"]) {
                let _ = writeln!(
                    self.main_tf,
                    "  key_id = \"{}\"",
                    escape_hcl(&redact_untrusted_text(&key_id))
                );
            }
            let _ = writeln!(
                self.main_tf,
                "  # STATE SECURITY WARNING: Terraform state stores SecureString values in plaintext; encrypt state backend."
            );
            self.warnings.push(IacWarning {
                code: "IAC_TF_SSM_SECURESTRING_STATE_RISK".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "SSM SecureString '{}' uses sensitive variable reference; Terraform state still records parameter values in plaintext",
                    node.id
                ),
            });
        }
    }
}

use std::fmt::Write as _;

use p2a_schema::Node;

use super::SecCtx;
use crate::checks::redact_untrusted_text;
use crate::descriptors::{descriptor, AwsResourceKey};
use crate::hcl_emit::network::allocate_unique_tf_addr;
use crate::hcl_emit::{escape_hcl, hcl_ident, json_to_hcl_literal};
use crate::model_helpers::is_bedrock_tf_type;
use crate::model_helpers::{is_placeholder_value, node_bool_arg, node_str_arg, node_val_arg};
use crate::types::IacWarning;

impl<'a> SecCtx<'a> {
    /// Emits `aws_bedrock_guardrail` and `aws_bedrock_model_invocation_logging_configuration`
    /// strictly from explicit non-placeholder metadata or connected Log Group / S3 evidence.
    pub(super) fn emit_bedrock_guardrails_and_logging(&mut self) {
        let mut bedrock_ids: Vec<String> = Vec::new();
        for node in &self.page.topology.nodes {
            let is_mapped_bedrock = self
                .node_tf_type
                .get(&node.id)
                .is_some_and(|t| is_bedrock_tf_type(t));
            if self.bedrock_targets.contains(&node.id) || is_mapped_bedrock {
                bedrock_ids.push(node.id.clone());
            }
        }

        for node_id in bedrock_ids {
            let Some(&node) = self.nodes_by_id.get(node_id.as_str()) else {
                continue;
            };
            self.emit_bedrock_guardrail_for_node(node);
            self.emit_bedrock_logging_for_node(node);
        }
    }

    fn emit_bedrock_guardrail_for_node(&mut self, node: &Node) {
        let gr_raw = node_str_arg(node, &["guardrail_id"]);
        let gr_valid = gr_raw.as_deref().filter(|v| !is_placeholder_value(v));
        let gr_enabled = node_bool_arg(node, &["guardrails_enabled"]);

        let has_explicit_policy = [
            "guardrail_policy",
            "content_policy_config",
            "topic_policy_config",
            "word_policy_config",
            "sensitive_information_policy_config",
            "blocked_input_messaging",
            "blocked_outputs_messaging",
        ]
        .iter()
        .any(|k| node_val_arg(node, &[k]).is_some());

        if gr_raw.is_some() && gr_valid.is_none() {
            self.warnings.push(IacWarning {
                code: "IAC_BEDROCK_GUARDRAIL_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "Bedrock '{}' specifies a placeholder guardrail_id; aws_bedrock_guardrail not fabricated",
                    node.id
                ),
            });
            return;
        }
        if gr_enabled == Some(false) {
            return;
        }
        if gr_valid.is_none() && !has_explicit_policy {
            if gr_enabled == Some(true) {
                self.warnings.push(IacWarning {
                    code: "IAC_BEDROCK_GUARDRAIL_INCOMPLETE".to_string(),
                    element_id: node.id.clone(),
                    message: format!(
                        "Bedrock '{}' sets guardrails_enabled=true without guardrail_id or policy configuration; aws_bedrock_guardrail omitted",
                        node.id
                    ),
                });
            }
            return;
        }

        if let Some(id_val) = gr_valid {
            if id_val.starts_with("arn:aws:bedrock:") && !has_explicit_policy {
                return;
            }
        }

        let gr_tf = descriptor(AwsResourceKey::BedrockGuardrail).tf_type;
        let ident = hcl_ident(&node.id);
        let (gr_ident, gr_addr) =
            allocate_unique_tf_addr(gr_tf, &format!("{ident}_guardrail"), &mut self.used_addrs);
        let gr_name = node_str_arg(node, &["guardrail_name"])
            .filter(|s| !is_placeholder_value(s))
            .or_else(|| {
                gr_valid
                    .filter(|v| !v.starts_with("arn:"))
                    .map(str::to_string)
            })
            .map(|s| redact_untrusted_text(&s))
            .unwrap_or_else(|| format!("${{var.project_name}}-{ident}-guardrail"));
        let blocked_in = node_str_arg(node, &["blocked_input_messaging"])
            .filter(|s| !is_placeholder_value(s))
            .map(|s| redact_untrusted_text(&s))
            .unwrap_or_else(|| "Input blocked by configured Bedrock guardrail.".to_string());
        let blocked_out = node_str_arg(node, &["blocked_outputs_messaging"])
            .filter(|s| !is_placeholder_value(s))
            .map(|s| redact_untrusted_text(&s))
            .unwrap_or_else(|| "Output blocked by configured Bedrock guardrail.".to_string());

        let _ = writeln!(
            self.out,
            "resource \"{gr_tf}\" \"{gr_ident}\" {{\n  name                      = \"{}\"\n  blocked_input_messaging   = \"{}\"\n  blocked_outputs_messaging = \"{}\"",
            escape_hcl(&gr_name),
            escape_hcl(&blocked_in),
            escape_hcl(&blocked_out)
        );
        if let Some(desc) = node_str_arg(node, &["guardrail_description"]) {
            let _ = writeln!(
                self.out,
                "  description               = \"{}\"",
                escape_hcl(&redact_untrusted_text(&desc))
            );
        }

        let mut emitted_policy_block = false;
        for block_key in [
            "content_policy_config",
            "topic_policy_config",
            "word_policy_config",
            "sensitive_information_policy_config",
        ] {
            if let Some(val) = node_val_arg(node, &[block_key]) {
                if val.is_object() {
                    let _ = writeln!(self.out, "  {block_key} {}", json_to_hcl_literal(&val));
                    emitted_policy_block = true;
                }
            }
        }
        if !emitted_policy_block {
            if let Some(val) = node_val_arg(node, &["guardrail_policy"]) {
                if val.is_object() {
                    let _ = writeln!(
                        self.out,
                        "  # Guardrail policy metadata reference: {}",
                        json_to_hcl_literal(&val)
                    );
                    emitted_policy_block = true;
                }
            }
        }
        if !emitted_policy_block {
            self.warnings.push(IacWarning {
                code: "IAC_BEDROCK_GUARDRAIL_POLICY_PARTIAL".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "Bedrock guardrail '{}' emitted without fabricated topic/content policy filters; supply curated content_policy_config/topic_policy_config",
                    node.id
                ),
            });
        }
        let safe_label = redact_untrusted_text(&node.label);
        let _ = writeln!(
            self.out,
            "  tags = {{\n    Name      = \"{} Guardrail\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
            escape_hcl(&safe_label)
        );
        self.emitted_resources.push(gr_addr);
    }

    fn emit_bedrock_logging_for_node(&mut self, node: &Node) {
        if node_bool_arg(node, &["invocation_logging_enabled"]) != Some(true) {
            return;
        }
        let cw_peer = self.find_connected_bedrock_dest(
            node.id.as_str(),
            descriptor(AwsResourceKey::LogGroup).tf_type,
        );
        let s3_peer = self.find_connected_bedrock_dest(
            node.id.as_str(),
            descriptor(AwsResourceKey::S3Bucket).tf_type,
        );

        let explicit_dest = node_str_arg(
            node,
            &[
                "logging_destination",
                "log_group_name",
                "log_destination_arn",
            ],
        )
        .filter(|s| !is_placeholder_value(s));
        let explicit_s3 = node_str_arg(node, &["logging_s3_bucket", "s3_bucket"])
            .filter(|s| !is_placeholder_value(s));

        let ident = hcl_ident(&node.id);
        let log_cfg_tf = descriptor(AwsResourceKey::BedrockLoggingConfig).tf_type;

        if let Some((_, lg_addr)) = cw_peer {
            let role_addr = self.emit_bedrock_logging_cw_role(&ident, Some(lg_addr));
            let (log_ident, log_addr) = allocate_unique_tf_addr(
                log_cfg_tf,
                &format!("{ident}_invocation_logging"),
                &mut self.used_addrs,
            );
            let _ = writeln!(
                self.out,
                "resource \"{log_cfg_tf}\" \"{log_ident}\" {{\n  logging_config {{\n    text_data_delivery_enabled      = true\n    image_data_delivery_enabled     = false\n    embedding_data_delivery_enabled = false\n    cloudwatch_config {{\n      log_group_name = {lg_addr}.name\n      role_arn       = {role_addr}.arn\n    }}\n  }}\n}}\n"
            );
            self.emitted_resources.push(log_addr);
        } else if let Some((_, s3_addr)) = s3_peer {
            self.emit_bedrock_logging_s3(&ident, &format!("{s3_addr}.id"));
        } else if let Some(dest) = explicit_dest {
            let safe_dest = redact_untrusted_text(&dest);
            if safe_dest.starts_with("arn:aws:s3:::") || safe_dest.starts_with("s3://") {
                let bucket = safe_dest
                    .trim_start_matches("arn:aws:s3:::")
                    .trim_start_matches("s3://")
                    .split('/')
                    .next()
                    .unwrap_or(&safe_dest);
                self.emit_bedrock_logging_s3(&ident, &format!("\"{}\"", escape_hcl(bucket)));
            } else {
                let role_addr = self.emit_bedrock_logging_cw_role(&ident, None);
                let (log_ident, log_addr) = allocate_unique_tf_addr(
                    log_cfg_tf,
                    &format!("{ident}_invocation_logging"),
                    &mut self.used_addrs,
                );
                let _ = writeln!(
                    self.out,
                    "resource \"{log_cfg_tf}\" \"{log_ident}\" {{\n  logging_config {{\n    text_data_delivery_enabled      = true\n    image_data_delivery_enabled     = false\n    embedding_data_delivery_enabled = false\n    cloudwatch_config {{\n      log_group_name = \"{}\"\n      role_arn       = {role_addr}.arn\n    }}\n  }}\n}}\n",
                    escape_hcl(&safe_dest)
                );
                self.emitted_resources.push(log_addr);
            }
        } else if let Some(bucket) = explicit_s3 {
            let safe_bucket = redact_untrusted_text(&bucket);
            self.emit_bedrock_logging_s3(&ident, &format!("\"{}\"", escape_hcl(&safe_bucket)));
        } else {
            self.warnings.push(IacWarning {
                code: "IAC_BEDROCK_LOGGING_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "Bedrock '{}' enables invocation_logging_enabled without a CloudWatch Log Group or S3 bucket destination; logging configuration omitted",
                    node.id
                ),
            });
        }
    }

    fn emit_bedrock_logging_cw_role(&mut self, ident: &str, lg_addr: Option<&str>) -> String {
        let role_tf = descriptor(AwsResourceKey::IamRole).tf_type;
        let pol_tf = descriptor(AwsResourceKey::IamRolePolicy).tf_type;
        let (role_ident, role_addr) = allocate_unique_tf_addr(
            role_tf,
            &format!("{ident}_bedrock_log_role"),
            &mut self.used_addrs,
        );
        let _ = writeln!(
            self.out,
            "resource \"{role_tf}\" \"{role_ident}\" {{\n  name               = \"${{var.project_name}}-{role_ident}\"\n  assume_role_policy = jsonencode({{ Version = \"2012-10-17\", Statement = [{{ Effect = \"Allow\", Action = \"sts:AssumeRole\", Principal = {{ Service = \"bedrock.amazonaws.com\" }} }}] }})\n}}\n"
        );
        self.emitted_resources.push(role_addr.clone());
        if let Some(addr) = lg_addr {
            let (pol_ident, pol_addr) = allocate_unique_tf_addr(
                pol_tf,
                &format!("{ident}_bedrock_log_policy"),
                &mut self.used_addrs,
            );
            let _ = writeln!(
                self.out,
                "resource \"{pol_tf}\" \"{pol_ident}\" {{\n  name   = \"${{var.project_name}}-{pol_ident}\"\n  role   = {role_addr}.id\n  policy = jsonencode({{ Version = \"2012-10-17\", Statement = [{{ Effect = \"Allow\", Action = [\"logs:CreateLogStream\", \"logs:PutLogEvents\"], Resource = {addr}.arn }}] }})\n}}\n"
            );
            self.emitted_resources.push(pol_addr);
        }
        role_addr
    }

    fn emit_bedrock_logging_s3(&mut self, ident: &str, bucket_expr: &str) {
        let log_cfg_tf = descriptor(AwsResourceKey::BedrockLoggingConfig).tf_type;
        let (log_ident, log_addr) = allocate_unique_tf_addr(
            log_cfg_tf,
            &format!("{ident}_invocation_logging"),
            &mut self.used_addrs,
        );
        let _ = writeln!(
            self.out,
            "resource \"{log_cfg_tf}\" \"{log_ident}\" {{\n  logging_config {{\n    text_data_delivery_enabled      = true\n    image_data_delivery_enabled     = false\n    embedding_data_delivery_enabled = false\n    s3_config {{\n      bucket_name = {bucket_expr}\n    }}\n  }}\n}}\n"
        );
        self.emitted_resources.push(log_addr);
    }

    fn find_connected_bedrock_dest(
        &self,
        node_id: &str,
        target_tf: &str,
    ) -> Option<(&'a Node, &'a str)> {
        for e in &self.page.topology.edges {
            let peer_id = if e.from == node_id {
                e.to.as_str()
            } else if e.to == node_id {
                e.from.as_str()
            } else {
                continue;
            };
            if self.node_tf_type.get(peer_id).map(String::as_str) == Some(target_tf) {
                let peer_node = *self.nodes_by_id.get(peer_id)?;
                let peer_addr = self.tf_ref_by_element.get(peer_id).map(String::as_str)?;
                return Some((peer_node, peer_addr));
            }
        }
        None
    }
}

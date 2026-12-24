use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_schema::{EdgeDirection, Node};
use serde_json::Value;

use super::bedrock::resolve_bedrock_grant;
use super::SecCtx;
use crate::checks::redact_untrusted_text;
use crate::descriptors::{by_tf_type, descriptor, iam_actions_for_tf, AwsResourceKey};
use crate::hcl_emit::network::allocate_unique_tf_addr;
use crate::hcl_emit::{escape_hcl, hcl_ident};
use crate::mapping::{resolve_ssm_param_type, SsmParamType};
use crate::types::IacWarning;

enum IamGrantResource {
    TfArn(String),
    Literal(String),
}

struct IamGrant {
    actions: Vec<String>,
    resources: Vec<IamGrantResource>,
}

impl<'a> SecCtx<'a> {
    /// Emits resource-based `aws_lambda_permission` blocks for EventBridge Rule -> Lambda invocations,
    /// kept strictly separate from IAM execution-role policies.
    pub(super) fn emit_lambda_resource_permissions(&mut self) {
        let rule_tf = descriptor(AwsResourceKey::EventRule).tf_type;
        let lambda_tf = descriptor(AwsResourceKey::LambdaFunction).tf_type;
        let perm_tf = descriptor(AwsResourceKey::LambdaPermission).tf_type;

        for edge in &self.page.topology.edges {
            let (Some(&from_node), Some(&to_node)) = (
                self.nodes_by_id.get(edge.from.as_str()),
                self.nodes_by_id.get(edge.to.as_str()),
            ) else {
                continue;
            };
            let (Some(from_tf), Some(to_tf)) = (
                self.node_tf_type.get(&from_node.id).map(String::as_str),
                self.node_tf_type.get(&to_node.id).map(String::as_str),
            ) else {
                continue;
            };
            if from_tf != rule_tf || to_tf != lambda_tf {
                continue;
            }
            let Some(lambda_addr) = self.tf_ref_by_element.get(&to_node.id).cloned() else {
                continue;
            };
            let rule_arn_expr = self
                .tf_ref_by_element
                .get(&from_node.id)
                .map(|a| format!("{a}.arn"))
                .or_else(|| {
                    from_node
                        .aws_ref
                        .as_ref()
                        .and_then(|r| r.arn.as_deref())
                        .map(|arn| format!("\"{}\"", escape_hcl(&redact_untrusted_text(arn))))
                });

            let base_ident = format!(
                "{}_invoke_{}",
                hcl_ident(&from_node.id),
                hcl_ident(&to_node.id)
            );
            let (perm_ident, perm_addr) =
                allocate_unique_tf_addr(perm_tf, &base_ident, &mut self.used_addrs);
            let _ = writeln!(
                self.out,
                "resource \"{perm_tf}\" \"{perm_ident}\" {{\n  statement_id  = \"AllowExecutionFromEventBridge_{}\"\n  action        = \"lambda:InvokeFunction\"\n  function_name = {lambda_addr}.function_name\n  principal     = \"events.amazonaws.com\"",
                hcl_ident(&from_node.id)
            );
            if let Some(src_arn) = rule_arn_expr {
                let _ = writeln!(self.out, "  source_arn    = {src_arn}");
            } else {
                self.warnings.push(IacWarning {
                    code: "IAC_IAM_EVIDENCE_INCOMPLETE".to_string(),
                    element_id: to_node.id.clone(),
                    message: format!(
                        "Lambda permission '{}' omitted source_arn because EventBridge rule '{}' ARN is unknown",
                        perm_addr, from_node.id
                    ),
                });
            }
            let _ = writeln!(self.out, "}}\n");
            self.emitted_resources.push(perm_addr);
        }
    }

    pub(super) fn emit_iam_least_privilege(&mut self) {
        let mut grants_by_compute: BTreeMap<String, Vec<IamGrant>> = BTreeMap::new();
        let mut existing_roles: BTreeMap<String, String> = BTreeMap::new();
        let role_tf = descriptor(AwsResourceKey::IamRole).tf_type;
        let policy_tf = descriptor(AwsResourceKey::IamPolicy).tf_type;
        let attach_tf = descriptor(AwsResourceKey::IamRolePolicyAttachment).tf_type;
        let ssm_tf = descriptor(AwsResourceKey::SsmParameter).tf_type;

        for edge in &self.page.topology.edges {
            let (Some(&from_node), Some(&to_node)) = (
                self.nodes_by_id.get(edge.from.as_str()),
                self.nodes_by_id.get(edge.to.as_str()),
            ) else {
                continue;
            };
            let from_tf = self.node_tf_type.get(&from_node.id).map(String::as_str);
            let to_tf = self.node_tf_type.get(&to_node.id).map(String::as_str);

            if let (Some(ft), Some(tt)) = (from_tf, to_tf) {
                if compute_principal(ft).is_some() && tt == role_tf {
                    if let Some(addr) = self.tf_ref_by_element.get(&to_node.id) {
                        existing_roles.insert(from_node.id.clone(), addr.clone());
                    }
                    continue;
                }
                if compute_principal(tt).is_some() && ft == role_tf {
                    if let Some(addr) = self.tf_ref_by_element.get(&from_node.id) {
                        existing_roles.insert(to_node.id.clone(), addr.clone());
                    }
                    continue;
                }
            }

            if from_tf.is_some_and(|t| compute_principal(t).is_some())
                && self.bedrock_targets.contains(&to_node.id)
            {
                let mapped_addr = self.tf_ref_by_element.get(&to_node.id).map(String::as_str);
                if let Some(spec) =
                    resolve_bedrock_grant(edge, to_node, mapped_addr, &mut self.warnings)
                {
                    let resources = spec
                        .resources
                        .into_iter()
                        .map(|r| {
                            if r.ends_with(".arn") && !r.starts_with("arn:") {
                                IamGrantResource::TfArn(r)
                            } else {
                                IamGrantResource::Literal(r)
                            }
                        })
                        .collect();
                    grants_by_compute
                        .entry(from_node.id.clone())
                        .or_default()
                        .push(IamGrant {
                            actions: spec.actions,
                            resources,
                        });
                }
                continue;
            }

            let (Some(ft), Some(tt)) = (from_tf, to_tf) else {
                continue;
            };
            let pair = if compute_principal(ft).is_some()
                && iam_actions_for_tf(tt, edge.relation).is_some()
            {
                Some((&from_node.id, to_node, tt))
            } else if edge.direction == EdgeDirection::Bidirectional
                && compute_principal(tt).is_some()
                && iam_actions_for_tf(ft, edge.relation).is_some()
            {
                Some((&to_node.id, from_node, ft))
            } else {
                None
            };
            let Some((compute_id, target_node, target_tf)) = pair else {
                continue;
            };
            let (Some(actions), Some(target_addr)) = (
                iam_actions_for_tf(target_tf, edge.relation),
                self.tf_ref_by_element.get(&target_node.id),
            ) else {
                continue;
            };
            let arn_expr = format!("{target_addr}.arn");
            let list = grants_by_compute.entry(compute_id.clone()).or_default();
            if !list.iter().any(|g| {
                g.resources
                    .iter()
                    .any(|r| matches!(r, IamGrantResource::TfArn(a) if a == &arn_expr))
            }) {
                list.push(IamGrant {
                    actions: actions.iter().map(|s| (*s).to_string()).collect(),
                    resources: vec![IamGrantResource::TfArn(arn_expr)],
                });
                if target_tf == ssm_tf
                    && resolve_ssm_param_type(target_node) == SsmParamType::SecureString
                {
                    if let Some(cmk) = explicit_cmk_arn(target_node) {
                        list.push(IamGrant {
                            actions: vec!["kms:Decrypt".to_string()],
                            resources: vec![IamGrantResource::Literal(cmk)],
                        });
                    }
                }
            }
        }

        for (compute_id, grants) in grants_by_compute {
            let Some(compute_node) = self.nodes_by_id.get(compute_id.as_str()) else {
                continue;
            };
            let principal = self
                .node_tf_type
                .get(&compute_id)
                .and_then(|t| compute_principal(t))
                .unwrap_or("ec2.amazonaws.com");
            let cident = hcl_ident(&compute_id);
            let safe_label = redact_untrusted_text(&compute_node.label);
            let role_addr = if let Some(existing) = existing_roles.get(&compute_id) {
                existing.clone()
            } else {
                let (role_ident, role_addr) = allocate_unique_tf_addr(
                    role_tf,
                    &format!("{cident}_exec_role"),
                    &mut self.used_addrs,
                );
                let _ = writeln!(
                    self.out,
                    "resource \"{role_tf}\" \"{role_ident}\" {{\n  name               = \"${{var.project_name}}-{role_ident}\"\n  assume_role_policy = jsonencode({{ Version = \"2012-10-17\", Statement = [{{ Effect = \"Allow\", Action = \"sts:AssumeRole\", Principal = {{ Service = \"{principal}\" }} }}] }})\n  tags = {{\n    Name      = \"{} Execution Role\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&safe_label)
                );
                self.emitted_resources.push(role_addr.clone());
                role_addr
            };
            let stmts: Vec<String> = grants
                .iter()
                .map(|grant| {
                    let quoted_acts: Vec<String> = grant
                        .actions
                        .iter()
                        .map(|a| format!("\"{}\"", escape_hcl(a)))
                        .collect();
                    let res_expr = if grant.resources.len() == 1 {
                        format_iam_resource(&grant.resources[0])
                    } else {
                        let items: Vec<String> =
                            grant.resources.iter().map(format_iam_resource).collect();
                        format!("[{}]", items.join(", "))
                    };
                    format!(
                        "{{ Effect = \"Allow\", Action = [{}], Resource = {res_expr} }}",
                        quoted_acts.join(", ")
                    )
                })
                .collect();
            let (pol_ident, pol_addr) = allocate_unique_tf_addr(
                policy_tf,
                &format!("{cident}_least_priv_policy"),
                &mut self.used_addrs,
            );
            let _ = writeln!(
                self.out,
                "resource \"{policy_tf}\" \"{pol_ident}\" {{\n  name   = \"${{var.project_name}}-{pol_ident}\"\n  policy = jsonencode({{ Version = \"2012-10-17\", Statement = [{}] }})\n}}\n",
                stmts.join(", ")
            );
            self.emitted_resources.push(pol_addr.clone());
            let (att_ident, att_addr) = allocate_unique_tf_addr(
                attach_tf,
                &format!("{cident}_policy_attach"),
                &mut self.used_addrs,
            );
            let _ = writeln!(
                self.out,
                "resource \"{attach_tf}\" \"{att_ident}\" {{\n  role       = {role_addr}.name\n  policy_arn = {pol_addr}.arn\n}}\n"
            );
            self.emitted_resources.push(att_addr);
        }
    }
}

fn format_iam_resource(res: &IamGrantResource) -> String {
    match res {
        IamGrantResource::TfArn(expr) => expr.clone(),
        IamGrantResource::Literal(lit) => format!("\"{}\"", escape_hcl(lit)),
    }
}

fn explicit_cmk_arn(node: &Node) -> Option<String> {
    for key in ["key_id", "kms_key_id"] {
        if let Some(v) = node
            .iac
            .as_ref()
            .and_then(|s| s.custom_args.get(key))
            .and_then(Value::as_str)
            .or_else(|| node.metadata.get(key).and_then(Value::as_str))
        {
            if v.starts_with("arn:aws:kms:") {
                return Some(redact_untrusted_text(v));
            }
        }
    }
    None
}

fn compute_principal(tf_type: &str) -> Option<&'static str> {
    by_tf_type(tf_type)
        .and_then(|d| d.iam_default_actions)
        .and_then(|i| i.compute_principal)
}

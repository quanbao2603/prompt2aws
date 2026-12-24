use std::collections::BTreeSet;
use std::fmt::Write as _;

use p2a_schema::{EdgeRelation, Node};

use super::context::HclResourceCtx;
use super::{escape_hcl, MainTfEmitter};
use crate::checks::redact_untrusted_text;
use crate::descriptors::{descriptor, AwsResourceKey};
use crate::model_helpers::{
    find_auth_peer, find_connected_peer, is_placeholder_value, node_bool_arg, node_f64_arg,
    node_str_arg, node_str_list_arg, node_u64_arg, PeerLookup,
};
use crate::types::IacWarning;

impl MainTfEmitter {
    pub(super) fn emit_cloudfront_body(
        &mut self,
        ctx: &HclResourceCtx<'_>,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) {
        let HclResourceCtx {
            page,
            node_tf_type,
            ident,
            node,
            ..
        } = *ctx;
        skip_args.extend([
            "oac_enabled",
            "origin_access_control",
            "origin_access_control_id",
            "oac_id",
            "waf_web_acl_id",
            "web_acl_id",
            "waf_enabled",
            "origin_domain_name",
        ]);
        let s3_tf = descriptor(AwsResourceKey::S3Bucket).tf_type;
        let waf_tf = descriptor(AwsResourceKey::WafV2WebAcl).tf_type;
        let cf_tf = descriptor(AwsResourceKey::CloudFrontDistribution).tf_type;
        let oac_tf = descriptor(AwsResourceKey::CloudFrontOac).tf_type;
        let s3_pol_tf = descriptor(AwsResourceKey::S3BucketPolicy).tf_type;
        let oac_prefix = format!("{oac_tf}.");
        let waf_prefix = format!("{waf_tf}.");

        let safe_label = redact_untrusted_text(&node.label);
        let lookup = PeerLookup {
            page,
            node_tf_type,
            ref_by_id: &self.tf_ref_by_element,
        };
        let s3_origin = find_connected_peer(&lookup, &node.id, s3_tf, true);
        let waf_peer = find_connected_peer(&lookup, &node.id, waf_tf, false);

        let oac_raw = node_str_arg(
            node,
            &[
                "origin_access_control",
                "origin_access_control_id",
                "oac_id",
            ],
        );
        let oac_valid_ref = oac_raw.as_deref().filter(|v| !is_placeholder_value(v));
        let oac_enabled = node_bool_arg(node, &["oac_enabled"]);

        if oac_raw.is_some() && oac_valid_ref.is_none() {
            self.warnings.push(IacWarning {
                code: "IAC_CLOUDFRONT_OAC_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CloudFront '{}' has a placeholder origin_access_control; omitted instead of fabricating OAC",
                    node.id
                ),
            });
        }

        let explicit_domain = node_str_arg(node, &["origin_domain_name"])
            .filter(|d| !is_placeholder_value(d))
            .map(|d| redact_untrusted_text(&d));

        let mut origin_domain_expr = "\"origin.example.internal\"".to_string();
        let mut origin_oac_expr: Option<String> = None;

        if let Some((s3_node, s3_addr)) = s3_origin {
            origin_domain_expr = format!("{s3_addr}.bucket_regional_domain_name");
            let wants_oac = oac_enabled == Some(true) || oac_valid_ref.is_some();
            if oac_enabled != Some(false) && wants_oac {
                let oac_ident = format!("{ident}_oac");
                let _ = writeln!(
                    companion_hcl,
                    "resource \"{oac_tf}\" \"{oac_ident}\" {{\n  name                              = \"${{var.project_name}}-{ident}-oac\"\n  description                       = \"OAC for {}\"\n  origin_access_control_origin_type = \"s3\"\n  signing_behavior                  = \"always\"\n  signing_protocol                  = \"sigv4\"\n}}\n",
                    escape_hcl(&safe_label)
                );
                self.mapped_resources.push(format!("{oac_tf}.{oac_ident}"));
                origin_oac_expr = Some(format!("{oac_tf}.{oac_ident}.id"));

                let has_policy_evidence = node_bool_arg(s3_node, &["oac_bucket_policy"])
                    == Some(true)
                    || s3_node.metadata.contains_key("bucket_policy")
                    || node_bool_arg(node, &["oac_bucket_policy"]) == Some(true);
                if has_policy_evidence {
                    let s3_ident = s3_addr
                        .split_once('.')
                        .map(|(_, r)| r)
                        .unwrap_or(&s3_node.id);
                    let pol_ident = format!("{s3_ident}_oac_policy");
                    let _ = writeln!(
                        companion_hcl,
                        "resource \"{s3_pol_tf}\" \"{pol_ident}\" {{\n  bucket = {s3_addr}.id\n  policy = jsonencode({{ Version = \"2012-10-17\", Statement = [{{ Sid = \"AllowCloudFrontServicePrincipalReadOnly\", Effect = \"Allow\", Principal = {{ Service = \"cloudfront.amazonaws.com\" }}, Action = \"s3:GetObject\", Resource = \"${{{s3_addr}.arn}}/*\", Condition = {{ StringEquals = {{ \"AWS:SourceArn\" = {cf_tf}.{ident}.arn }} }} }}] }})\n}}\n"
                    );
                    self.mapped_resources
                        .push(format!("{s3_pol_tf}.{pol_ident}"));
                } else {
                    self.warnings.push(IacWarning {
                        code: "IAC_CLOUDFRONT_BUCKET_POLICY_MISSING".to_string(),
                        element_id: s3_node.id.clone(),
                        message: format!(
                            "CloudFront '{}' attaches OAC to S3 '{}', but S3 lacks explicit bucket_policy/oac_bucket_policy evidence; omitted broad bucket policy",
                            node.id, s3_node.id
                        ),
                    });
                }
            } else {
                self.warnings.push(IacWarning {
                    code: "IAC_CLOUDFRONT_OAC_MISSING".to_string(),
                    element_id: node.id.clone(),
                    message: format!(
                        "CloudFront '{}' points to S3 '{}' without enabled Origin Access Control (OAC)",
                        node.id, s3_node.id
                    ),
                });
            }
        } else {
            if let Some(ref dom) = explicit_domain {
                origin_domain_expr = format!("\"{}\"", escape_hcl(dom));
                if oac_enabled != Some(false) {
                    if let Some(oac_val) = oac_valid_ref {
                        if dom.contains(".s3.") {
                            let oac_ident = format!("{ident}_oac");
                            let _ = writeln!(
                                companion_hcl,
                                "resource \"{oac_tf}\" \"{oac_ident}\" {{\n  name                              = \"${{var.project_name}}-{ident}-oac\"\n  description                       = \"OAC for {}\"\n  origin_access_control_origin_type = \"s3\"\n  signing_behavior                  = \"always\"\n  signing_protocol                  = \"sigv4\"\n}}\n",
                                escape_hcl(&safe_label)
                            );
                            self.mapped_resources.push(format!("{oac_tf}.{oac_ident}"));
                            origin_oac_expr = Some(format!("{oac_tf}.{oac_ident}.id"));
                        } else if oac_val.starts_with(&oac_prefix) || oac_val.starts_with("var.") {
                            origin_oac_expr = Some(oac_val.to_string());
                        } else {
                            origin_oac_expr = Some(format!("\"{}\"", escape_hcl(oac_val)));
                        }
                    }
                }
            }
            if (oac_enabled == Some(true) || oac_valid_ref.is_some()) && origin_oac_expr.is_none() {
                self.warnings.push(IacWarning {
                    code: "IAC_CLOUDFRONT_OAC_INCOMPLETE".to_string(),
                    element_id: node.id.clone(),
                    message: format!(
                        "CloudFront '{}' specifies OAC intent without an S3 origin in topology or origin_domain_name; OAC omitted",
                        node.id
                    ),
                });
            }
        }

        let oac_line = origin_oac_expr
            .map(|expr| format!("\n    origin_access_control_id = {expr}"))
            .unwrap_or_default();

        let waf_raw = node_str_arg(node, &["waf_web_acl_id", "web_acl_id"]);
        let waf_valid = waf_raw.as_deref().filter(|v| !is_placeholder_value(v));
        let waf_enabled = node_bool_arg(node, &["waf_enabled"]);
        let waf_line = if let Some((_, waf_addr)) = waf_peer {
            format!("\n  web_acl_id = {waf_addr}.arn")
        } else if let Some(val) = waf_valid {
            let safe = redact_untrusted_text(val);
            if safe.starts_with(&waf_prefix) || safe.starts_with("var.") {
                format!("\n  web_acl_id = {safe}")
            } else {
                format!("\n  web_acl_id = \"{}\"", escape_hcl(&safe))
            }
        } else {
            if waf_raw.is_some() || waf_enabled == Some(true) {
                self.warnings.push(IacWarning {
                    code: "IAC_CLOUDFRONT_WAF_INCOMPLETE".to_string(),
                    element_id: node.id.clone(),
                    message: format!(
                        "CloudFront '{}' lacks a connected AWS WAF node or non-placeholder waf_web_acl_id; web_acl_id omitted",
                        node.id
                    ),
                });
            }
            String::new()
        };

        let _ = writeln!(
            self.main_tf,
            "  enabled = true\n  comment = \"{}\"{waf_line}\n  origin {{\n    domain_name = {origin_domain_expr}\n    origin_id   = \"{ident}-origin\"{oac_line}\n  }}\n  default_cache_behavior {{\n    allowed_methods        = [\"GET\", \"HEAD\"]\n    cached_methods         = [\"GET\", \"HEAD\"]\n    target_origin_id       = \"{ident}-origin\"\n    viewer_protocol_policy = \"redirect-to-https\"\n    forwarded_values {{\n      query_string = false\n      cookies {{\n        forward = \"none\"\n      }}\n    }}\n  }}\n  restrictions {{\n    geo_restriction {{\n      restriction_type = \"none\"\n    }}\n  }}\n  viewer_certificate {{\n    cloudfront_default_certificate = true\n  }}",
            escape_hcl(&safe_label)
        );
    }

    pub(super) fn emit_apigateway_body(
        &mut self,
        ctx: &HclResourceCtx<'_>,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) {
        skip_args.extend([
            "authorizer_type",
            "jwt_issuer",
            "authorizer_issuer",
            "jwt_audience",
            "authorizer_audience",
            "cognito_client_id",
            "authorizer_uri",
            "lambda_authorizer_arn",
            "throttling_rate_limit",
            "throttling_burst_limit",
            "throttling_enabled",
            "stage_name",
        ]);
        let _ = writeln!(
            self.main_tf,
            "  name          = \"${{var.project_name}}-{}\"\n  protocol_type = \"HTTP\"",
            ctx.ident
        );

        self.emit_apigw_authorizer_companion(ctx, companion_hcl);
        self.emit_apigw_stage_companion(ctx.ident, ctx.node, companion_hcl);
    }

    fn emit_apigw_authorizer_companion(
        &mut self,
        ctx: &HclResourceCtx<'_>,
        companion_hcl: &mut String,
    ) {
        let HclResourceCtx {
            page,
            node_tf_type,
            ident,
            node,
            ..
        } = *ctx;
        let auth_raw = node_str_arg(node, &["authorizer_type"]).map(|s| s.to_ascii_uppercase());
        if auth_raw.as_deref() == Some("NONE") {
            self.warnings.push(IacWarning {
                code: "IAC_APIGW_AUTH_DISABLED".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "API Gateway '{}' sets authorizer_type=NONE; no authorizer emitted",
                    node.id
                ),
            });
            return;
        }
        if matches!(auth_raw.as_deref(), Some("IAM" | "AWS_IAM")) {
            let _ = writeln!(
                self.main_tf,
                "  # Route authorization configured via AWS_IAM (no API Gateway v2 authorizer block required)"
            );
            return;
        }

        let cog_tf = descriptor(AwsResourceKey::CognitoUserPool).tf_type;
        let lam_tf = descriptor(AwsResourceKey::LambdaFunction).tf_type;
        let api_tf = descriptor(AwsResourceKey::ApiGatewayV2Api).tf_type;
        let auth_tf = descriptor(AwsResourceKey::ApiGatewayAuthorizer).tf_type;

        let lookup = PeerLookup {
            page,
            node_tf_type,
            ref_by_id: &self.tf_ref_by_element,
        };
        let auth_cognito = find_auth_peer(&lookup, &node.id, cog_tf);
        let auth_lambda = find_auth_peer(&lookup, &node.id, lam_tf);

        let has_auth_edge = page.topology.edges.iter().any(|e| {
            e.relation == Some(EdgeRelation::Auth) && (e.from == node.id || e.to == node.id)
        });
        let effective_kind = auth_raw.as_deref().or_else(|| {
            if auth_cognito.is_some() {
                Some("COGNITO")
            } else if auth_lambda.is_some() {
                Some("LAMBDA")
            } else {
                None
            }
        });

        match effective_kind {
            Some("JWT" | "COGNITO") => {
                let issuer_expr = node_str_arg(node, &["jwt_issuer", "authorizer_issuer"])
                    .filter(|s| !is_placeholder_value(s))
                    .map(|s| format!("\"{}\"", escape_hcl(&redact_untrusted_text(&s))))
                    .or_else(|| {
                        auth_cognito.map(|(_, addr)| format!("\"https://${{{addr}.endpoint}}\""))
                    });
                let audiences: Vec<String> = node_str_list_arg(
                    node,
                    &["jwt_audience", "authorizer_audience", "cognito_client_id"],
                )
                .into_iter()
                .filter(|s| !is_placeholder_value(s))
                .map(|s| format!("\"{}\"", escape_hcl(&redact_untrusted_text(&s))))
                .collect();

                if let (Some(issuer), false) = (issuer_expr, audiences.is_empty()) {
                    let auth_ident = format!("{ident}_authorizer");
                    let _ = writeln!(
                        companion_hcl,
                        "resource \"{auth_tf}\" \"{auth_ident}\" {{\n  api_id           = {api_tf}.{ident}.id\n  authorizer_type  = \"JWT\"\n  identity_sources = [\"$request.header.Authorization\"]\n  name             = \"${{var.project_name}}-{ident}-jwt-auth\"\n  jwt_configuration {{\n    audience = [{}]\n    issuer   = {issuer}\n  }}\n}}\n",
                        audiences.join(", ")
                    );
                    self.mapped_resources
                        .push(format!("{auth_tf}.{auth_ident}"));
                } else {
                    self.warnings.push(IacWarning {
                        code: "IAC_APIGW_AUTHORIZER_INCOMPLETE".to_string(),
                        element_id: node.id.clone(),
                        message: format!(
                            "API Gateway '{}' JWT/COGNITO authorizer requires explicit jwt_issuer and jwt_audience; placeholder authorizer omitted",
                            node.id
                        ),
                    });
                }
            }
            Some("LAMBDA" | "REQUEST") => {
                let uri_expr = node_str_arg(node, &["authorizer_uri", "lambda_authorizer_arn"])
                    .filter(|s| !is_placeholder_value(s))
                    .map(|s| format!("\"{}\"", escape_hcl(&redact_untrusted_text(&s))))
                    .or_else(|| auth_lambda.map(|(_, addr)| format!("{addr}.invoke_arn")));

                if let Some(uri) = uri_expr {
                    let auth_ident = format!("{ident}_authorizer");
                    let _ = writeln!(
                        companion_hcl,
                        "resource \"{auth_tf}\" \"{auth_ident}\" {{\n  api_id                            = {api_tf}.{ident}.id\n  authorizer_type                   = \"REQUEST\"\n  authorizer_uri                    = {uri}\n  authorizer_payload_format_version = \"2.0\"\n  identity_sources                  = [\"$request.header.Authorization\"]\n  name                              = \"${{var.project_name}}-{ident}-lambda-auth\"\n}}\n"
                    );
                    self.mapped_resources
                        .push(format!("{auth_tf}.{auth_ident}"));
                } else {
                    self.warnings.push(IacWarning {
                        code: "IAC_APIGW_AUTHORIZER_INCOMPLETE".to_string(),
                        element_id: node.id.clone(),
                        message: format!(
                            "API Gateway '{}' LAMBDA authorizer requires connected Lambda or authorizer_uri; authorizer omitted",
                            node.id
                        ),
                    });
                }
            }
            Some(other) => {
                self.warnings.push(IacWarning {
                    code: "IAC_APIGW_AUTHORIZER_INCOMPLETE".to_string(),
                    element_id: node.id.clone(),
                    message: format!(
                        "API Gateway '{}' has unsupported authorizer_type '{other}'; omitted",
                        node.id
                    ),
                });
            }
            None if has_auth_edge => {
                self.warnings.push(IacWarning {
                    code: "IAC_APIGW_AUTHORIZER_INCOMPLETE".to_string(),
                    element_id: node.id.clone(),
                    message: format!(
                        "API Gateway '{}' has an Auth edge without Cognito/Lambda target or authorizer_type details; omitted",
                        node.id
                    ),
                });
            }
            None => {}
        }
    }

    fn emit_apigw_stage_companion(&mut self, ident: &str, node: &Node, companion_hcl: &mut String) {
        let rate = node_f64_arg(node, &["throttling_rate_limit"]);
        let burst = node_u64_arg(node, &["throttling_burst_limit"]).filter(|&b| b > 0);
        let throttling_enabled = node_bool_arg(node, &["throttling_enabled"]);
        let stage_name = node_str_arg(node, &["stage_name"])
            .filter(|s| !is_placeholder_value(s))
            .unwrap_or_else(|| "$default".to_string());

        match (rate, burst) {
            (Some(r), Some(b)) => {
                let api_tf = descriptor(AwsResourceKey::ApiGatewayV2Api).tf_type;
                let stage_tf = descriptor(AwsResourceKey::ApiGatewayStage).tf_type;
                let stage_ident = format!("{ident}_stage");
                let rate_str = if r.fract() == 0.0 {
                    format!("{}", r as u64)
                } else {
                    format!("{r}")
                };
                let _ = writeln!(
                    companion_hcl,
                    "resource \"{stage_tf}\" \"{stage_ident}\" {{\n  api_id      = {api_tf}.{ident}.id\n  name        = \"{}\"\n  auto_deploy = true\n  default_route_settings {{\n    throttling_rate_limit  = {rate_str}\n    throttling_burst_limit = {b}\n  }}\n}}\n",
                    escape_hcl(&redact_untrusted_text(&stage_name))
                );
                self.mapped_resources
                    .push(format!("{stage_tf}.{stage_ident}"));
            }
            _ => {
                if throttling_enabled == Some(true)
                    || node.metadata.contains_key("throttling_rate_limit")
                    || node.metadata.contains_key("throttling_burst_limit")
                {
                    self.warnings.push(IacWarning {
                        code: "IAC_APIGW_THROTTLING_INCOMPLETE".to_string(),
                        element_id: node.id.clone(),
                        message: format!(
                            "API Gateway '{}' requires both positive throttling_rate_limit and throttling_burst_limit; defaults not fabricated",
                            node.id
                        ),
                    });
                }
            }
        }
    }
}

use std::collections::BTreeSet;

use p2a_security_core::Redactor;

use super::{HclDiagnostic, HclSeverity, ParsedHclBlock};
use crate::descriptors::{by_tf_type, descriptor, AwsResourceKey};
use crate::model_helpers::is_iam_tf_type;

pub(super) fn scan_threat_model_lines(
    file: &str,
    content: &str,
    redactor: &Redactor,
    diagnostics: &mut Vec<HclDiagnostic>,
) {
    for (idx, line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        if trimmed.contains("provisioner")
            && (trimmed.contains("local-exec") || trimmed.contains("remote-exec"))
        {
            diagnostics.push(HclDiagnostic {
                code: "IAC_PROVISIONER_BLOCKED".to_string(),
                severity: HclSeverity::Error,
                file: file.to_string(),
                line: line_no,
                message: "Terraform local-exec/remote-exec provisioner blocks are forbidden by security policy".to_string(),
            });
        }
        if trimmed.starts_with("backend ") && !trimmed.contains("\"local\"") {
            diagnostics.push(HclDiagnostic {
                code: "IAC_REMOTE_BACKEND_BLOCKED".to_string(),
                severity: HclSeverity::Error,
                file: file.to_string(),
                line: line_no,
                message:
                    "Remote Terraform backend blocks are blocked in offline/sandboxed validation"
                        .to_string(),
            });
        }
        let (_, red_rep) = redactor.redact_text(trimmed);
        if red_rep.redacted_count > 0 {
            diagnostics.push(HclDiagnostic {
                code: "IAC_SECRET_DETECTED".to_string(),
                severity: HclSeverity::Error,
                file: file.to_string(),
                line: line_no,
                message: "Plaintext secret or credential pattern detected in HCL source"
                    .to_string(),
            });
        }
    }
}

pub(super) fn validate_resource_block(
    b: &ParsedHclBlock,
    seen_addresses: &mut BTreeSet<String>,
    resource_addresses: &mut Vec<String>,
    diagnostics: &mut Vec<HclDiagnostic>,
) {
    if b.labels.len() < 2 {
        diagnostics.push(HclDiagnostic {
            code: "IAC_HCL_INVALID_RESOURCE".to_string(),
            severity: HclSeverity::Error,
            file: b.file.clone(),
            line: b.line,
            message: "resource block must declare both type and name labels".to_string(),
        });
    } else {
        let addr = format!("{}.{}", b.labels[0], b.labels[1]);
        if !seen_addresses.insert(addr.clone()) {
            diagnostics.push(HclDiagnostic {
                code: "IAC_DUPLICATE_RESOURCE".to_string(),
                severity: HclSeverity::Error,
                file: b.file.clone(),
                line: b.line,
                message: format!("duplicate Terraform resource address '{addr}'"),
            });
        } else {
            resource_addresses.push(addr);
        }
    }

    if b.raw_body.contains("0.0.0.0/0")
        && (b.raw_body.contains("22")
            || b.raw_body.contains("3389")
            || b.raw_body.contains("5432")
            || b.raw_body.contains("3306"))
    {
        diagnostics.push(HclDiagnostic {
            code: "IAC_PUBLIC_INGRESS".to_string(),
            severity: HclSeverity::Warning,
            file: b.file.clone(),
            line: b.line,
            message: "Security group resource allows 0.0.0.0/0 ingress on a sensitive port"
                .to_string(),
        });
    }
    if b.labels.first().is_some_and(|t| is_iam_tf_type(t))
        && (b.raw_body.contains("\"*\"") || b.raw_body.contains(":*"))
    {
        diagnostics.push(HclDiagnostic {
            code: "IAC_IAM_WILDCARD".to_string(),
            severity: HclSeverity::Warning,
            file: b.file.clone(),
            line: b.line,
            message: "IAM resource contains wildcard '*' privileges".to_string(),
        });
    }
    if b.raw_body.contains("storage_encrypted = false")
        || b.raw_body.contains("publicly_accessible = true")
    {
        diagnostics.push(HclDiagnostic {
            code: "IAC_INSECURE_DATASTORE".to_string(),
            severity: HclSeverity::Warning,
            file: b.file.clone(),
            line: b.line,
            message: "Datastore disables storage_encrypted or enables publicly_accessible"
                .to_string(),
        });
    }
}

pub(super) fn validate_module_block(b: &ParsedHclBlock, diagnostics: &mut Vec<HclDiagnostic>) {
    let Some(src) = b.attributes.get("source") else {
        return;
    };
    let cleaned = src.trim_matches('"');
    if cleaned.contains("..") {
        diagnostics.push(HclDiagnostic {
            code: "IAC_MODULE_PATH_ESCAPE".to_string(),
            severity: HclSeverity::Error,
            file: b.file.clone(),
            line: b.line,
            message: format!("module source '{cleaned}' attempts parent directory traversal"),
        });
    } else if cleaned.starts_with("http://")
        || cleaned.starts_with("https://")
        || cleaned.starts_with("git::")
    {
        diagnostics.push(HclDiagnostic {
            code: "IAC_EXTERNAL_MODULE_BLOCKED".to_string(),
            severity: HclSeverity::Error,
            file: b.file.clone(),
            line: b.line,
            message: format!("external unallowlisted module source '{cleaned}' is blocked offline"),
        });
    }
}

pub(super) fn validate_cross_resource_security(
    blocks: &[ParsedHclBlock],
    diagnostics: &mut Vec<HclDiagnostic>,
) {
    let stage_tf = descriptor(AwsResourceKey::ApiGatewayStage).tf_type;
    let cf_tf = descriptor(AwsResourceKey::CloudFrontDistribution).tf_type;
    let api_tf = descriptor(AwsResourceKey::ApiGatewayV2Api).tf_type;
    let s3_prefix = format!("{}.", descriptor(AwsResourceKey::S3Bucket).tf_type);

    let mut stage_refs = Vec::new();
    for b in blocks {
        if b.block_type != "resource" {
            continue;
        }
        let kind = b.labels.first().map(String::as_str).unwrap_or("");
        if kind == stage_tf {
            stage_refs.push(b.raw_body.as_str());
            let rate = extract_body_number(&b.raw_body, "throttling_rate_limit");
            let burst = extract_body_number(&b.raw_body, "throttling_burst_limit");
            if !rate.is_some_and(|v| v > 0.0) || !burst.is_some_and(|v| v > 0.0) {
                diagnostics.push(HclDiagnostic {
                    code: "IAC_APIGW_STAGE_NO_THROTTLING".to_string(),
                    severity: HclSeverity::Warning,
                    file: b.file.clone(),
                    line: b.line,
                    message: "aws_apigatewayv2_stage lacks positive throttling_rate_limit and throttling_burst_limit".to_string(),
                });
            }
        }
    }

    for b in blocks {
        if b.block_type != "resource" {
            continue;
        }
        let kind = b.labels.first().map(String::as_str).unwrap_or("");
        if kind == cf_tf {
            let targets_s3 = b.raw_body.contains(&s3_prefix)
                || b.raw_body.contains("s3_origin_config")
                || b.raw_body.contains(".s3.")
                || b.raw_body.contains("bucket_regional_domain_name");
            if targets_s3 && !b.raw_body.contains("origin_access_control_id") {
                diagnostics.push(HclDiagnostic {
                    code: "IAC_CLOUDFRONT_S3_NO_OAC".to_string(),
                    severity: HclSeverity::Warning,
                    file: b.file.clone(),
                    line: b.line,
                    message: "CloudFront distribution targeting S3 origin lacks origin_access_control_id (OAC)".to_string(),
                });
            }
        } else if kind == api_tf {
            if let Some(name) = b.labels.get(1) {
                let api_ref = format!("{api_tf}.{name}");
                let _ = by_tf_type(api_tf);
                if !stage_refs.iter().any(|s| s.contains(&api_ref)) {
                    diagnostics.push(HclDiagnostic {
                        code: "IAC_APIGW_STAGE_NO_THROTTLING".to_string(),
                        severity: HclSeverity::Warning,
                        file: b.file.clone(),
                        line: b.line,
                        message: format!(
                            "API Gateway v2 '{name}' has no aws_apigatewayv2_stage with throttling configured"
                        ),
                    });
                }
            }
        }
    }
}

fn extract_body_number(raw_body: &str, key: &str) -> Option<f64> {
    for line in raw_body.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(key) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rhs) = rest.strip_prefix('=') else {
            continue;
        };
        let token = rhs.trim().trim_end_matches(',').trim();
        if let Ok(val) = token.parse::<f64>() {
            return Some(val);
        }
    }
    None
}

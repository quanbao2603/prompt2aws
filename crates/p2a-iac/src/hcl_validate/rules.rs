use std::collections::BTreeSet;

use p2a_security_core::Redactor;

use super::{HclDiagnostic, HclSeverity, ParsedHclBlock};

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
    if b.labels.first().is_some_and(|t| t.starts_with("aws_iam_"))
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

//! Pure offline HCL parser & static security validator (`ECA-3`, `AGENTS.md` §7.2).
//!
//! Enforces strict size/depth limits, balanced HCL syntax, duplicate resource address detection,
//! and threat-model guardrails (provisioners, remote backend credentials, module path escapes,
//! plaintext secrets, public ingress, IAM wildcards, unencrypted stateful storage).

use std::collections::{BTreeMap, BTreeSet};

use p2a_security::Redactor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_HCL_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_HCL_DEPTH: usize = 32;
pub const MAX_HCL_BLOCKS: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HclSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HclDiagnostic {
    pub code: String,
    pub severity: HclSeverity,
    pub file: String,
    pub line: usize,
    pub message: String,
}

/// Structured top-level HCL block extracted by the offline parser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParsedHclBlock {
    pub file: String,
    pub line: usize,
    pub block_type: String,
    pub labels: Vec<String>,
    pub attributes: BTreeMap<String, String>,
    pub raw_body: String,
}

/// Complete offline HCL validation report with per-file SHA-256 provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HclValidationReport {
    pub valid: bool,
    pub mode: String,
    pub files_hashes: BTreeMap<String, String>,
    pub block_count: usize,
    pub resource_addresses: Vec<String>,
    pub diagnostics: Vec<HclDiagnostic>,
}

impl HclValidationReport {
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == HclSeverity::Error)
            .count()
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("sha256:{}", hex::encode(h.finalize()))
}

/// Parses top-level HCL blocks with strict byte/depth/block limits and balanced syntax checking.
pub fn parse_hcl_blocks(
    file_name: &str,
    source: &str,
) -> (Vec<ParsedHclBlock>, Vec<HclDiagnostic>) {
    let mut blocks = Vec::new();
    let mut diags = Vec::new();

    if source.len() > MAX_HCL_BYTES {
        diags.push(HclDiagnostic {
            code: "IAC_HCL_SIZE_LIMIT".to_string(),
            severity: HclSeverity::Error,
            file: file_name.to_string(),
            line: 1,
            message: format!(
                "HCL input exceeds max budget ({} > {MAX_HCL_BYTES} bytes)",
                source.len()
            ),
        });
        return (blocks, diags);
    }

    let mut depth: usize = 0;
    let mut current_header: Option<(usize, String, Vec<String>)> = None;
    let mut current_body = String::new();
    let mut current_attrs: BTreeMap<String, String> = BTreeMap::new();
    let mut in_block_comment = false;

    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        if in_block_comment {
            if trimmed.contains("*/") {
                in_block_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                in_block_comment = true;
            }
            continue;
        }

        // Count quotes and braces outside strings on this line
        let mut in_str = false;
        let mut escaped = false;
        let mut opens = 0usize;
        let mut closes = 0usize;
        for ch in trimmed.chars() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' && in_str {
                escaped = true;
                continue;
            }
            if ch == '"' {
                in_str = !in_str;
                continue;
            }
            if !in_str {
                if ch == '{' {
                    opens += 1;
                } else if ch == '}' {
                    closes += 1;
                }
            }
        }
        if in_str {
            diags.push(HclDiagnostic {
                code: "IAC_HCL_UNTERMINATED_STRING".to_string(),
                severity: HclSeverity::Error,
                file: file_name.to_string(),
                line: line_no,
                message: "unterminated string literal in HCL".to_string(),
            });
        }

        if depth == 0 && opens > 0 {
            let before_brace = trimmed.split('{').next().unwrap_or_default().trim();
            let (btype, labels) = parse_block_header(before_brace);
            if btype.is_empty() {
                diags.push(HclDiagnostic {
                    code: "IAC_HCL_SYNTAX_ERROR".to_string(),
                    severity: HclSeverity::Error,
                    file: file_name.to_string(),
                    line: line_no,
                    message: "expected HCL block keyword before '{'".to_string(),
                });
            } else {
                current_header = Some((line_no, btype, labels));
                current_body.clear();
                current_attrs.clear();
            }
        } else if depth >= 1 {
            current_body.push_str(raw_line);
            current_body.push('\n');
            if depth == 1 {
                if let Some((k, v)) = parse_key_value(trimmed) {
                    current_attrs.insert(k, v);
                }
            }
        }

        if opens > 0 {
            depth = depth.saturating_add(opens);
            if depth > MAX_HCL_DEPTH {
                diags.push(HclDiagnostic {
                    code: "IAC_HCL_DEPTH_LIMIT".to_string(),
                    severity: HclSeverity::Error,
                    file: file_name.to_string(),
                    line: line_no,
                    message: format!("HCL nesting depth exceeded {MAX_HCL_DEPTH}"),
                });
                return (blocks, diags);
            }
        }
        if closes > depth {
            diags.push(HclDiagnostic {
                code: "IAC_HCL_UNBALANCED_BRACES".to_string(),
                severity: HclSeverity::Error,
                file: file_name.to_string(),
                line: line_no,
                message: "unexpected closing '}' in HCL".to_string(),
            });
            depth = 0;
        } else {
            depth -= closes;
        }

        if depth == 0 {
            if let Some((start_line, block_type, labels)) = current_header.take() {
                if blocks.len() >= MAX_HCL_BLOCKS {
                    diags.push(HclDiagnostic {
                        code: "IAC_HCL_BLOCK_LIMIT".to_string(),
                        severity: HclSeverity::Error,
                        file: file_name.to_string(),
                        line: line_no,
                        message: format!("HCL block count exceeded {MAX_HCL_BLOCKS}"),
                    });
                    return (blocks, diags);
                }
                blocks.push(ParsedHclBlock {
                    file: file_name.to_string(),
                    line: start_line,
                    block_type,
                    labels,
                    attributes: std::mem::take(&mut current_attrs),
                    raw_body: std::mem::take(&mut current_body),
                });
            }
        }
    }

    if depth != 0 {
        diags.push(HclDiagnostic {
            code: "IAC_HCL_UNBALANCED_BRACES".to_string(),
            severity: HclSeverity::Error,
            file: file_name.to_string(),
            line: source.lines().count().max(1),
            message: format!("unclosed HCL block(s): {depth} brace(s) still open at EOF"),
        });
    }

    (blocks, diags)
}

fn parse_block_header(header: &str) -> (String, Vec<String>) {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in header.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if ch.is_whitespace() && !in_quotes {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    if tokens.is_empty() {
        return (String::new(), Vec::new());
    }
    let btype = tokens.remove(0);
    (btype, tokens)
}

fn parse_key_value(line: &str) -> Option<(String, String)> {
    let (left, right) = line.split_once('=')?;
    let key = left.trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let val = right.trim().trim_end_matches(',').trim();
    Some((key.to_string(), val.to_string()))
}

/// Validates one or more Terraform `.tf` files completely offline (syntax + static security policy).
pub fn validate_hcl_files(files: &BTreeMap<String, String>) -> HclValidationReport {
    let mut files_hashes = BTreeMap::new();
    let mut diagnostics = Vec::new();
    let mut resource_addresses = Vec::new();
    let mut seen_addresses = BTreeSet::new();
    let mut block_count = 0usize;
    let redactor = Redactor::new();

    for (name, content) in files {
        files_hashes.insert(name.clone(), sha256_hex(content.as_bytes()));
        let (blocks, mut parse_diags) = parse_hcl_blocks(name, content);
        diagnostics.append(&mut parse_diags);
        block_count += blocks.len();

        // Threat-model line scan for provisioners, remote backend credentials, and plaintext secrets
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
                    file: name.clone(),
                    line: line_no,
                    message: "Terraform local-exec/remote-exec provisioner blocks are forbidden by security policy".to_string(),
                });
            }
            if trimmed.starts_with("backend ") && !trimmed.contains("\"local\"") {
                diagnostics.push(HclDiagnostic {
                    code: "IAC_REMOTE_BACKEND_BLOCKED".to_string(),
                    severity: HclSeverity::Error,
                    file: name.clone(),
                    line: line_no,
                    message: "Remote Terraform backend blocks are blocked in offline/sandboxed validation".to_string(),
                });
            }
            let (_, red_rep) = redactor.redact_text(trimmed);
            if red_rep.redacted_count > 0 {
                diagnostics.push(HclDiagnostic {
                    code: "IAC_SECRET_DETECTED".to_string(),
                    severity: HclSeverity::Error,
                    file: name.clone(),
                    line: line_no,
                    message: "Plaintext secret or credential pattern detected in HCL source"
                        .to_string(),
                });
            }
        }

        for b in &blocks {
            if b.block_type == "resource" {
                if b.labels.len() < 2 {
                    diagnostics.push(HclDiagnostic {
                        code: "IAC_HCL_INVALID_RESOURCE".to_string(),
                        severity: HclSeverity::Error,
                        file: b.file.clone(),
                        line: b.line,
                        message: "resource block must declare both type and name labels"
                            .to_string(),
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

                // Static security checks on resource body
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
                        message:
                            "Security group resource allows 0.0.0.0/0 ingress on a sensitive port"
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
                        message:
                            "Datastore disables storage_encrypted or enables publicly_accessible"
                                .to_string(),
                    });
                }
            } else if b.block_type == "module" {
                if let Some(src) = b.attributes.get("source") {
                    let cleaned = src.trim_matches('"');
                    if cleaned.contains("..") {
                        diagnostics.push(HclDiagnostic {
                            code: "IAC_MODULE_PATH_ESCAPE".to_string(),
                            severity: HclSeverity::Error,
                            file: b.file.clone(),
                            line: b.line,
                            message: format!(
                                "module source '{cleaned}' attempts parent directory traversal"
                            ),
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
                            message: format!(
                                "external unallowlisted module source '{cleaned}' is blocked offline"
                            ),
                        });
                    }
                }
            }
        }
    }

    resource_addresses.sort();
    let valid = !diagnostics.iter().any(|d| d.severity == HclSeverity::Error);
    HclValidationReport {
        valid,
        mode: "offline-static".to_string(),
        files_hashes,
        block_count,
        resource_addresses,
        diagnostics,
    }
}

//! Pure offline HCL parser & static security validator (`ECA-3`, `AGENTS.md` §7.2).
//!
//! Enforces strict size/depth limits, balanced HCL syntax, duplicate resource address detection,
//! and threat-model guardrails (provisioners, remote backend credentials, module path escapes,
//! plaintext secrets, public ingress, IAM wildcards, unencrypted stateful storage).

mod parser;
mod rules;

use std::collections::{BTreeMap, BTreeSet};

use p2a_security_core::Redactor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use parser::parse_hcl_blocks;
use rules::{
    scan_threat_model_lines, validate_cross_resource_security, validate_module_block,
    validate_resource_block,
};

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

/// Validates one or more Terraform `.tf` files completely offline (syntax + static security policy).
pub fn validate_hcl_files(files: &BTreeMap<String, String>) -> HclValidationReport {
    let mut files_hashes = BTreeMap::new();
    let mut diagnostics = Vec::new();
    let mut resource_addresses = Vec::new();
    let mut seen_addresses = BTreeSet::new();
    let mut all_blocks = Vec::new();
    let mut block_count = 0usize;
    let redactor = Redactor::new();

    for (name, content) in files {
        files_hashes.insert(name.clone(), sha256_hex(content.as_bytes()));
        let (blocks, mut parse_diags) = parse_hcl_blocks(name, content);
        diagnostics.append(&mut parse_diags);
        block_count += blocks.len();

        scan_threat_model_lines(name, content, &redactor, &mut diagnostics);
        for b in &blocks {
            if b.block_type == "resource" {
                validate_resource_block(
                    b,
                    &mut seen_addresses,
                    &mut resource_addresses,
                    &mut diagnostics,
                );
            } else if b.block_type == "module" {
                validate_module_block(b, &mut diagnostics);
            }
        }
        all_blocks.extend(blocks);
    }
    validate_cross_resource_security(&all_blocks, &mut diagnostics);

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

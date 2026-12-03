//! CLI subcommands for Executable Cloud Architecture (`ECA-1`..`ECA-7`, §9):
//! - `prompt2aws review <file> [--budget <usd>] [--format json|markdown] [--include-na]`
//! - `prompt2aws guardrails <file> [--strict] [--budget <usd>] [--json]`
//! - `prompt2aws iac validate <path> [--terraform-cli <bin>] [--json]`
//! - `prompt2aws iac import <path> --kind terraform|tfjson|cloudformation [--out <file>]`
//! - `prompt2aws sync diff --diagram <doc> --source <path> [--kind terraform|tfjson|cloudformation] [--json]`
//! - `prompt2aws sync propose --diagram <doc> --source <path> [--kind ...] [--direction diagram-to-iac|iac-to-diagram]`

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Subcommand, ValueEnum};
use p2a_application::ArchitectureGovernanceService;
use p2a_drift::SourceOfTruthPolicy;
use p2a_infrastructure::build_iac_cli_validator;
use p2a_schema::{parse_json, parse_yaml, to_canonical_yaml, ArchitectureDocument};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReviewFormat {
    Markdown,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum IacSourceKindArg {
    Terraform,
    Tfjson,
    Cloudformation,
}

impl IacSourceKindArg {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Terraform => "terraform",
            Self::Tfjson => "tfjson",
            Self::Cloudformation => "cloudformation",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SyncDirectionArg {
    DiagramToIac,
    IacToDiagram,
}

#[derive(Debug, Subcommand)]
pub enum IacCommands {
    /// Validate Terraform HCL files offline (and optionally via allowlisted sandboxed terraform/tofu CLI).
    Validate {
        /// Path to a `.tf` file or directory containing `.tf` files.
        path: PathBuf,
        /// Optional allowlisted path to `terraform` or `tofu` binary for sandboxed `validate -json`.
        #[arg(long)]
        terraform_cli: Option<PathBuf>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Import Terraform HCL, Terraform `show -json`, or CloudFormation/CDK template as a preview document.
    Import {
        /// Path to source file or directory.
        path: PathBuf,
        /// IaC source format.
        #[arg(long, value_enum, default_value_t = IacSourceKindArg::Terraform)]
        kind: IacSourceKindArg,
        /// Dry-run preview only (never overwrites existing files without explicit --out).
        #[arg(long, default_value_t = true)]
        dry_run: bool,
        /// Optional output path for preview `.p2a.yaml`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Emit JSON preview envelope.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SyncCommands {
    /// Compare a canonical diagram against Terraform / TF JSON / CloudFormation source (Drift Report).
    Diff {
        /// Path to canonical `.p2a.yaml` or `.p2a.json` diagram.
        #[arg(long)]
        diagram: PathBuf,
        /// Path to external IaC source file or directory.
        #[arg(long)]
        source: PathBuf,
        /// External IaC format.
        #[arg(long, value_enum, default_value_t = IacSourceKindArg::Terraform)]
        kind: IacSourceKindArg,
        /// Emit JSON DriftReport.
        #[arg(long)]
        json: bool,
    },
    /// Generate an approval-gated directional sync proposal (Diagram->IaC or IaC->Diagram).
    Propose {
        /// Path to canonical `.p2a.yaml` or `.p2a.json` diagram.
        #[arg(long)]
        diagram: PathBuf,
        /// Path to external IaC source file or directory.
        #[arg(long)]
        source: PathBuf,
        /// External IaC format.
        #[arg(long, value_enum, default_value_t = IacSourceKindArg::Terraform)]
        kind: IacSourceKindArg,
        /// Sync direction.
        #[arg(long, value_enum, default_value_t = SyncDirectionArg::IacToDiagram)]
        direction: SyncDirectionArg,
    },
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_arch_doc(path: &Path) -> Result<ArchitectureDocument, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("failed reading '{}': {e}", path.display()))?;
    let is_json = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if is_json {
        parse_json(&raw).map_err(|e| e.to_string())
    } else {
        parse_yaml(&raw).map_err(|e| e.to_string())
    }
}

fn load_hcl_files(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    if path.is_file() {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("main.tf")
            .to_string();
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed reading '{}': {e}", path.display()))?;
        files.insert(name, text);
    } else if path.is_dir() {
        let entries = fs::read_dir(path)
            .map_err(|e| format!("failed reading directory '{}': {e}", path.display()))?;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("tf"))
            {
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file.tf")
                    .to_string();
                let text = fs::read_to_string(&p)
                    .map_err(|e| format!("failed reading '{}': {e}", p.display()))?;
                files.insert(name, text);
            }
        }
    } else {
        return Err(format!("path '{}' does not exist", path.display()));
    }
    if files.is_empty() {
        return Err(format!("no .tf files found at '{}'", path.display()));
    }
    Ok(files)
}

fn read_source_concat(path: &Path, kind: IacSourceKindArg) -> Result<(String, String), String> {
    let source_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("iac_source")
        .to_string();
    if matches!(kind, IacSourceKindArg::Terraform) && path.is_dir() {
        let files = load_hcl_files(path)?;
        let mut combined = String::new();
        for (name, body) in files {
            combined.push_str(&format!("# file: {name}\n{body}\n"));
        }
        return Ok((source_id, combined));
    }
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed reading '{}': {e}", path.display()))?;
    Ok((source_id, content))
}

pub fn handle_review(
    file: &Path,
    budget: Option<f64>,
    format: ReviewFormat,
    include_na: bool,
) -> Result<(), String> {
    let doc = load_arch_doc(file)?;
    let gov = ArchitectureGovernanceService::new();
    let bundle = gov.review_document(&doc, budget, Vec::new(), now_epoch(), false, include_na)?;
    match format {
        ReviewFormat::Markdown => print!("{}", bundle.markdown_report),
        ReviewFormat::Json => {
            let out = serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())?;
            println!("{out}");
        }
    }
    Ok(())
}

pub fn handle_guardrails(
    file: &Path,
    strict: bool,
    budget: Option<f64>,
    json_out: bool,
) -> Result<bool, String> {
    let doc = load_arch_doc(file)?;
    let gov = ArchitectureGovernanceService::new();
    let bundle = gov.review_document(&doc, budget, Vec::new(), now_epoch(), strict, false)?;
    if json_out {
        let out = serde_json::to_string_pretty(&bundle.review).map_err(|e| e.to_string())?;
        println!("{out}");
    } else {
        println!(
            "Guardrails ({}): {} | open={} unknown={} blocking={} | est=${:.2}/mo",
            if strict { "strict" } else { "standard" },
            if bundle.review.guardrail_passed {
                "PASS"
            } else {
                "BLOCKED"
            },
            bundle.review.summary.open_count,
            bundle.review.summary.unknown_count,
            bundle.review.summary.blocking_guardrails,
            bundle.pricing.total_monthly_usd_est
        );
        for f in &bundle.review.findings {
            println!(
                "  [{}] ({}/{}) {} -> {:?}",
                f.rule_id,
                f.severity.as_str(),
                f.status.as_str(),
                f.title,
                f.affected_ids
            );
        }
    }
    Ok(bundle.review.guardrail_passed)
}

pub fn handle_iac_command(cmd: IacCommands) -> Result<bool, String> {
    let gov = ArchitectureGovernanceService::new();
    match cmd {
        IacCommands::Validate {
            path,
            terraform_cli,
            json,
        } => {
            let files = load_hcl_files(&path)?;
            if let Some(bin) = terraform_cli {
                let runner = build_iac_cli_validator(&bin).map_err(|e| e.to_string())?;
                let (offline, cli_out) = gov.validate_iac_with_cli(&files, runner.as_ref())?;
                let passed = offline.valid && cli_out.valid;
                if json {
                    let payload = serde_json::json!({
                        "offline": offline,
                        "cli": cli_out,
                        "passed": passed
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?
                    );
                } else {
                    println!(
                        "IaC Validate (offline + CLI): {} | blocks={} | cli_exit={}",
                        if passed { "PASS" } else { "FAIL" },
                        offline.block_count,
                        cli_out.exit_code
                    );
                }
                Ok(passed)
            } else {
                let rep = gov.validate_iac_offline(&files);
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&rep).map_err(|e| e.to_string())?
                    );
                } else {
                    println!(
                        "IaC Validate (offline): {} | files={} blocks={} resources={} diagnostics={}",
                        if rep.valid { "PASS" } else { "FAIL" },
                        rep.files_hashes.len(),
                        rep.block_count,
                        rep.resource_addresses.len(),
                        rep.diagnostics.len()
                    );
                    for d in &rep.diagnostics {
                        println!("  [{}] {}:{} {}", d.code, d.file, d.line, d.message);
                    }
                }
                Ok(rep.valid)
            }
        }
        IacCommands::Import {
            path,
            kind,
            dry_run: _,
            out,
            json,
        } => {
            let (source_id, content) = read_source_concat(&path, kind)?;
            let preview = gov.import_iac_preview(kind.as_str(), &source_id, &content)?;
            if let Some(target) = out {
                let yaml = to_canonical_yaml(&preview.document).map_err(|e| e.to_string())?;
                fs::write(&target, yaml)
                    .map_err(|e| format!("failed writing '{}': {e}", target.display()))?;
            }
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&preview).map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "IaC Import Preview ({}): mapped={} unknown={} warnings={} requires_approval={}",
                    preview.source_kind,
                    preview.mapped_count,
                    preview.unknown_resources.len(),
                    preview.warnings.len(),
                    preview.requires_approval
                );
            }
            Ok(true)
        }
    }
}

pub fn handle_sync_command(cmd: SyncCommands) -> Result<(), String> {
    let gov = ArchitectureGovernanceService::new();
    match cmd {
        SyncCommands::Diff {
            diagram,
            source,
            kind,
            json,
        } => {
            let doc = load_arch_doc(&diagram)?;
            let (source_id, content) = read_source_concat(&source, kind)?;
            let bundle = gov.compare_diagram_against_iac(
                &doc,
                kind.as_str(),
                &source_id,
                &content,
                SourceOfTruthPolicy::ManualApprovalMerge,
                &format!("epoch:{}", now_epoch()),
            )?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&bundle.drift).map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "Drift Report ({}): in_sync={} drift_items={} stale_candidates={} requires_approval={}",
                    bundle.drift.report_id,
                    bundle.drift.in_sync_count,
                    bundle.drift.items.len(),
                    bundle.drift.stale_candidates.len(),
                    bundle.drift.requires_approval
                );
                for item in &bundle.drift.items {
                    println!(
                        "  [{:?}] {} ({}) stale={} -> {}",
                        item.kind,
                        item.identity_key,
                        item.resource_type,
                        item.stale_candidate,
                        item.recommended_action
                    );
                }
            }
            Ok(())
        }
        SyncCommands::Propose {
            diagram,
            source,
            kind,
            direction,
        } => {
            let doc = load_arch_doc(&diagram)?;
            let (source_id, content) = read_source_concat(&source, kind)?;
            let bundle = gov.compare_diagram_against_iac(
                &doc,
                kind.as_str(),
                &source_id,
                &content,
                SourceOfTruthPolicy::ManualApprovalMerge,
                &format!("epoch:{}", now_epoch()),
            )?;
            match direction {
                SyncDirectionArg::IacToDiagram => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&bundle.source_to_diagram_proposal)
                            .map_err(|e| e.to_string())?
                    );
                }
                SyncDirectionArg::DiagramToIac => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&bundle.diagram_to_iac_proposal)
                            .map_err(|e| e.to_string())?
                    );
                }
            }
            Ok(())
        }
    }
}

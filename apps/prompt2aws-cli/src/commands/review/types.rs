//! Shared CLI argument & enum types for `review`, `guardrails`, and batch threshold helpers.

use std::path::PathBuf;

use clap::{Args, ValueEnum};
use p2a_application::{ArchitectureReviewBundle, GovernanceFailOn};

use crate::commands::input::BatchInputTargetArgs;
use crate::composition_builders::CliReadAccess;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum FailOnThreshold {
    #[default]
    None,
    Critical,
    High,
    Medium,
    Low,
}

impl FailOnThreshold {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    pub const fn to_governance(self) -> GovernanceFailOn {
        match self {
            Self::None => GovernanceFailOn::None,
            Self::Critical => GovernanceFailOn::Critical,
            Self::High => GovernanceFailOn::High,
            Self::Medium => GovernanceFailOn::Medium,
            Self::Low => GovernanceFailOn::Low,
        }
    }

    pub const fn from_governance(value: GovernanceFailOn) -> Self {
        match value {
            GovernanceFailOn::None => Self::None,
            GovernanceFailOn::Critical => Self::Critical,
            GovernanceFailOn::High => Self::High,
            GovernanceFailOn::Medium => Self::Medium,
            GovernanceFailOn::Low => Self::Low,
        }
    }
}

pub fn bundle_fails_threshold(
    runtime: &dyn CliReadAccess,
    bundle: &ArchitectureReviewBundle,
    threshold: FailOnThreshold,
) -> bool {
    runtime
        .read_services()
        .bundle_fails_threshold(bundle, threshold.to_governance())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ReviewFormat {
    Markdown,
    Json,
    Sarif,
    #[value(name = "pr-comment")]
    PrComment,
}

#[derive(Debug, Args)]
pub struct ReviewArgs {
    #[command(flatten)]
    pub target: BatchInputTargetArgs,
    #[arg(long)]
    pub budget: Option<f64>,
    #[arg(long, value_enum, default_value_t = ReviewFormat::Markdown)]
    pub format: ReviewFormat,
    #[arg(long)]
    pub include_na: bool,
    #[arg(long, value_name = "FINDING_ID")]
    pub autofix: Option<String>,
    #[arg(long)]
    pub apply: bool,
    #[arg(long)]
    pub expected_revision: Option<u64>,
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,
    #[arg(long)]
    pub yes: bool,
    #[arg(long, value_name = "PATH")]
    pub waivers: Option<PathBuf>,
    #[arg(long)]
    pub fail_on_expired_waivers: bool,
    #[arg(long, value_enum)]
    pub fail_on: Option<FailOnThreshold>,
    #[arg(long)]
    pub use_workspace_policy: bool,
    #[arg(long)]
    pub live_aws: bool,
    #[arg(long, default_value = "us-east-1")]
    pub region: String,
    #[arg(long)]
    pub profile: Option<String>,
    #[arg(long)]
    pub sources: Option<String>,
    #[arg(long)]
    pub wa_workload: Option<String>,
    #[arg(long)]
    pub wa_lens: Option<String>,
    #[arg(long, default_value_t = 500)]
    pub max_findings: usize,
}

#[derive(Debug, Args)]
pub struct GuardrailsArgs {
    #[command(flatten)]
    pub target: BatchInputTargetArgs,
    #[arg(long)]
    pub strict: bool,
    #[arg(long, value_enum)]
    pub fail_on: Option<FailOnThreshold>,
    #[arg(long)]
    pub budget: Option<f64>,
    #[arg(long, value_name = "PATH")]
    pub waivers: Option<PathBuf>,
    #[arg(long)]
    pub fail_on_expired_waivers: bool,
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,
    #[arg(long)]
    pub yes: bool,
    #[arg(long)]
    pub json: bool,
    #[arg(long)]
    pub use_workspace_policy: bool,
}

//! Extended workbench MCP tool argument schemas (`Simulation v2`, Mermaid import, Arch Spec, MiniStack).

use p2a_ports::ministack_sandbox::SandboxServiceKind;
use p2a_schema::model::{NodeSimProfile, SimEndpoint};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

fn deser_normalized_str<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    Ok(raw.trim().to_ascii_lowercase())
}

/// Routing mode for multi-edge fan-out nodes in `p2a_run_simulation` (Simulation v2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SimulationRoutingModeArg {
    FanOut,
    SinglePath,
}

impl SimulationRoutingModeArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FanOut => "fan_out",
            Self::SinglePath => "single_path",
        }
    }
}

impl<'de> Deserialize<'de> for SimulationRoutingModeArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "fan_out" | "fan-out" => Ok(Self::FanOut),
            "single_path" | "single-path" => Ok(Self::SinglePath),
            other => Err(serde::de::Error::custom(format!(
                "unsupported routing_mode '{other}'; expected fan_out or single_path"
            ))),
        }
    }
}

/// Per-node fault-injection / What-If simulation profile override (`p2a_run_simulation` v2).
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SimulationNodeOverrideArg {
    /// Target topology node ID.
    pub node_id: String,
    /// Optional latency override in milliseconds.
    #[serde(default)]
    pub latency_ms: Option<f64>,
    /// Optional failure/injection rate percentage (`0.0..=100.0`).
    #[serde(default)]
    pub failure_rate_pct: Option<f64>,
    /// Optional concurrency limit.
    #[serde(default)]
    pub concurrency_limit: Option<u32>,
    /// Optional cache hit rate percentage (`0.0..=100.0`).
    #[serde(default)]
    pub cache_hit_rate_pct: Option<f64>,
    /// Optional queue max depth.
    #[serde(default)]
    pub queue_max_depth: Option<u32>,
    /// Optional cold-start toggle.
    #[serde(default)]
    pub cold_start_enabled: Option<bool>,
    /// Optional requests-per-second cap.
    #[serde(default)]
    pub requests_per_second: Option<f64>,
    /// Optional gateway/API endpoint profiles.
    #[serde(default)]
    pub endpoints: Option<Vec<Value>>,
}

impl SimulationNodeOverrideArg {
    pub fn into_node_sim_profile(self) -> Result<NodeSimProfile, String> {
        let endpoints = match self.endpoints {
            Some(raw) if !raw.is_empty() => {
                serde_json::from_value::<Vec<SimEndpoint>>(Value::Array(raw))
                    .map_err(|err| format!("invalid node_overrides endpoints: {err}"))?
            }
            _ => Vec::new(),
        };
        Ok(NodeSimProfile {
            enabled: Some(true),
            latency_ms: self.latency_ms,
            failure_rate_pct: self.failure_rate_pct,
            concurrency_limit: self.concurrency_limit,
            cache_hit_rate_pct: self.cache_hit_rate_pct,
            queue_max_depth: self.queue_max_depth,
            cold_start_enabled: self.cold_start_enabled,
            requests_per_second: self.requests_per_second,
            endpoints,
        })
    }
}

/// Run bounded discrete-event simulation (v2 supports RPS, burst multiplier, routing mode,
/// control-flow edges, and per-node What-If fault overrides).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunSimulationArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Optional page ID scope (defaults to the first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Deterministic PRNG seed (default `42`).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Initial synthetic request volume (`1..=50_000`, default `200`).
    #[serde(default)]
    pub initial_requests: Option<u32>,
    /// Hard discrete-event step cap (`1..=500_000`, default `50_000`).
    #[serde(default)]
    pub max_events: Option<u64>,
    /// Optional arrival rate in requests per second (Simulation v2).
    #[serde(default)]
    pub target_rps: Option<f64>,
    /// Optional burst traffic multiplier (`>= 1.0`, Simulation v2).
    #[serde(default)]
    pub burst_multiplier: Option<f64>,
    /// Routing mode for multi-edge fan-out (`fan_out` | `single_path`, default `fan_out`).
    #[serde(default)]
    pub routing_mode: Option<SimulationRoutingModeArg>,
    /// Include observability / control-flow edges during simulation (default `false`).
    #[serde(default)]
    pub include_control_flow: Option<bool>,
    /// Optional per-node RAM-only What-If fault-injection overrides.
    #[serde(default)]
    pub node_overrides: Vec<SimulationNodeOverrideArg>,
}

/// Preview-only Mermaid flowchart / sequenceDiagram import (`requires_approval: true`;
/// persists `pending_approval` proposal only, never auto-commits).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportMermaidPreviewArgs {
    /// Mermaid flowchart/sequenceDiagram source text (bounded <= 2 MiB).
    pub mermaid: String,
    /// Optional target document ID (creates pre-doc draft or overwrite proposal when existing).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional default page name when importing.
    #[serde(default)]
    pub page_name: Option<String>,
    /// Enable strict AWS scope/profile validation rules on imported nodes.
    #[serde(default)]
    pub strict_aws: bool,
}

/// Generate a deterministic offline Markdown Architecture Specification from a diagram (read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateSpecArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Optional page ID scope (defaults to all pages).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Optional AWS region override for header/pricing sections.
    #[serde(default)]
    pub region: Option<String>,
}

/// Action for strictly loopback-confined local MiniStack sandbox (`p2a_ministack_sandbox`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MiniStackSandboxActionArg {
    Plan,
    Deploy,
    Teardown,
    Console,
    SimulateHybrid,
}

impl<'de> Deserialize<'de> for MiniStackSandboxActionArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "plan" => Ok(Self::Plan),
            "deploy" => Ok(Self::Deploy),
            "teardown" => Ok(Self::Teardown),
            "console" => Ok(Self::Console),
            "simulate_hybrid" | "simulate-hybrid" => Ok(Self::SimulateHybrid),
            other => Err(serde::de::Error::custom(format!(
                "unsupported action '{other}'; expected plan, deploy, teardown, console, or simulate_hybrid"
            ))),
        }
    }
}

/// Service kind for interactive MiniStack Mini-Console actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SandboxServiceKindArg {
    S3,
    Lambda,
    Dynamodb,
    Sqs,
    Sns,
    Eventbridge,
    Kinesis,
    ApiGateway,
    Iam,
    Kms,
    SecretsManager,
    Ssm,
    CloudwatchLogs,
}

impl SandboxServiceKindArg {
    pub const fn into_kind(self) -> SandboxServiceKind {
        match self {
            Self::S3 => SandboxServiceKind::S3,
            Self::Lambda => SandboxServiceKind::Lambda,
            Self::Dynamodb => SandboxServiceKind::DynamoDb,
            Self::Sqs => SandboxServiceKind::Sqs,
            Self::Sns => SandboxServiceKind::Sns,
            Self::Eventbridge => SandboxServiceKind::EventBridge,
            Self::Kinesis => SandboxServiceKind::Kinesis,
            Self::ApiGateway => SandboxServiceKind::ApiGateway,
            Self::Iam => SandboxServiceKind::Iam,
            Self::Kms => SandboxServiceKind::Kms,
            Self::SecretsManager => SandboxServiceKind::SecretsManager,
            Self::Ssm => SandboxServiceKind::Ssm,
            Self::CloudwatchLogs => SandboxServiceKind::CloudWatchLogs,
        }
    }
}

impl<'de> Deserialize<'de> for SandboxServiceKindArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = deser_normalized_str(d)?;
        let kind = SandboxServiceKind::parse_alias(&raw)
            .ok_or_else(|| serde::de::Error::custom(format!("unsupported service_kind '{raw}'")))?;
        Ok(Self::from_kind(kind))
    }
}

impl SandboxServiceKindArg {
    pub const fn from_kind(kind: SandboxServiceKind) -> Self {
        match kind {
            SandboxServiceKind::S3 => Self::S3,
            SandboxServiceKind::Lambda => Self::Lambda,
            SandboxServiceKind::DynamoDb => Self::Dynamodb,
            SandboxServiceKind::Sqs => Self::Sqs,
            SandboxServiceKind::Sns => Self::Sns,
            SandboxServiceKind::EventBridge => Self::Eventbridge,
            SandboxServiceKind::Kinesis => Self::Kinesis,
            SandboxServiceKind::ApiGateway => Self::ApiGateway,
            SandboxServiceKind::Iam => Self::Iam,
            SandboxServiceKind::Kms => Self::Kms,
            SandboxServiceKind::SecretsManager => Self::SecretsManager,
            SandboxServiceKind::Ssm => Self::Ssm,
            SandboxServiceKind::CloudWatchLogs => Self::CloudwatchLogs,
        }
    }
}

/// Strictly loopback-confined local MiniStack sandbox operations
/// (`plan`, `deploy`, `teardown`, `console`, `simulate_hybrid`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct MiniStackSandboxArgs {
    /// Target operations: `plan | deploy | teardown | console | simulate_hybrid`.
    pub action: MiniStackSandboxActionArg,
    /// Target architecture document ID (required for `plan`, `deploy`, `teardown`, `simulate_hybrid`).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional page ID scope (defaults to the first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Loopback MiniStack endpoint (`http://127.0.0.1:4566`, `localhost`, or `[::1]` only).
    #[serde(default)]
    pub endpoint: Option<String>,
    /// AWS region (defaults to `us-east-1`).
    #[serde(default)]
    pub region: Option<String>,
    /// Service kind (required for `console`).
    #[serde(default)]
    pub service_kind: Option<SandboxServiceKindArg>,
    /// Resource name deployed in local MiniStack (required for `console`).
    #[serde(default)]
    pub resource_name: Option<String>,
    /// Console action identifier (required for `console`).
    #[serde(default)]
    pub console_action: Option<String>,
    /// Optional JSON payload for `console`.
    #[serde(default)]
    pub payload: Option<Value>,
    /// Deterministic simulation seed for `simulate_hybrid`.
    #[serde(default)]
    pub seed: Option<u64>,
    /// Initial synthetic request count for `simulate_hybrid`.
    #[serde(default)]
    pub initial_requests: Option<u32>,
    /// Maximum discrete events budget for `simulate_hybrid`.
    #[serde(default)]
    pub max_events: Option<u64>,
    /// Optional subset of node IDs to probe in `simulate_hybrid`.
    #[serde(default)]
    pub node_ids: Option<Vec<String>>,
}

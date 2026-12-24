//! Pure core port contract for the strictly loopback-confined MiniStack local sandbox
//! (deploy/teardown of up to 13 local AWS service emulations, interactive consoles, and live latency probes).
//!
//! Zero OS/network/clock/runtime dependencies (Gate 1 pure core).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{BoxFuture, CancellationCheck, PortError};

/// The 13 local AWS services supported by the MiniStack sandbox backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxServiceKind {
    S3,
    Lambda,
    DynamoDb,
    Sqs,
    Sns,
    EventBridge,
    Kinesis,
    ApiGateway,
    Iam,
    Kms,
    SecretsManager,
    Ssm,
    CloudWatchLogs,
}

impl SandboxServiceKind {
    pub const ALL: &'static [Self] = &[
        Self::S3,
        Self::Lambda,
        Self::DynamoDb,
        Self::Sqs,
        Self::Sns,
        Self::EventBridge,
        Self::Kinesis,
        Self::ApiGateway,
        Self::Iam,
        Self::Kms,
        Self::SecretsManager,
        Self::Ssm,
        Self::CloudWatchLogs,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S3 => "s3",
            Self::Lambda => "lambda",
            Self::DynamoDb => "dynamodb",
            Self::Sqs => "sqs",
            Self::Sns => "sns",
            Self::EventBridge => "eventbridge",
            Self::Kinesis => "kinesis",
            Self::ApiGateway => "api_gateway",
            Self::Iam => "iam",
            Self::Kms => "kms",
            Self::SecretsManager => "secrets_manager",
            Self::Ssm => "ssm",
            Self::CloudWatchLogs => "cloudwatch_logs",
        }
    }

    /// Parses a canonical or dashed/underscored service alias (case-insensitive, trimmed).
    pub fn parse_alias(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "s3" => Some(Self::S3),
            "lambda" => Some(Self::Lambda),
            "dynamodb" | "dynamo_db" | "dynamo-db" => Some(Self::DynamoDb),
            "sqs" => Some(Self::Sqs),
            "sns" => Some(Self::Sns),
            "eventbridge" | "event_bridge" | "event-bridge" => Some(Self::EventBridge),
            "kinesis" => Some(Self::Kinesis),
            "api_gateway" | "api-gateway" | "apigateway" => Some(Self::ApiGateway),
            "iam" => Some(Self::Iam),
            "kms" => Some(Self::Kms),
            "secrets_manager" | "secrets-manager" | "secretsmanager" => Some(Self::SecretsManager),
            "ssm" => Some(Self::Ssm),
            "cloudwatch_logs" | "cloudwatch-logs" | "cloudwatchlogs" => Some(Self::CloudWatchLogs),
            _ => None,
        }
    }

    /// Returns `true` for the 8 services with rich interactive Mini-Console workflows
    /// (plus SSM/SecretsManager parameter/secret inspection).
    pub const fn has_console(self) -> bool {
        matches!(
            self,
            Self::S3
                | Self::Sqs
                | Self::DynamoDb
                | Self::Lambda
                | Self::Sns
                | Self::EventBridge
                | Self::ApiGateway
                | Self::CloudWatchLogs
                | Self::Ssm
                | Self::SecretsManager
        )
    }
}

/// One planned local sandbox resource derived from a diagram node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxResourceSpec {
    pub node_id: String,
    pub label: String,
    pub service_kind: SandboxServiceKind,
    pub resource_name: String,
    #[serde(default)]
    pub config: BTreeMap<String, Value>,
}

/// Outcome status for a single sandbox deploy / teardown operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxDeployStatus {
    Planned,
    Deployed,
    AlreadyExists,
    Deleted,
    Unsupported,
    Failed,
}

/// Per-node deploy, teardown, or plan outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxResourceOutcome {
    pub node_id: String,
    pub label: String,
    pub service_kind: Option<SandboxServiceKind>,
    pub resource_name: String,
    pub status: SandboxDeployStatus,
    pub endpoint_ref: Option<String>,
    pub message: String,
    pub duration_ms: u64,
}

/// Batch request for deploying, tearing down, or probing local MiniStack sandbox resources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxDeployRequest {
    pub endpoint: String,
    pub region: String,
    pub resources: Vec<SandboxResourceSpec>,
}

/// Interactive console operation request for a deployed local MiniStack resource.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxConsoleRequest {
    pub endpoint: String,
    pub region: String,
    pub service_kind: SandboxServiceKind,
    pub resource_name: String,
    pub action: String,
    #[serde(default)]
    pub payload: Value,
}

/// Result of an interactive Mini-Console operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxConsoleResponse {
    pub ok: bool,
    pub status_code: u16,
    pub latency_ms: u64,
    pub data: Value,
    pub message: String,
}

/// Live probe result measuring real loopback round-trip latency for hybrid simulation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxProbeOutcome {
    pub node_id: String,
    pub service_kind: SandboxServiceKind,
    pub resource_name: String,
    pub reachable: bool,
    pub latency_ms: f64,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

/// Outbound port for local MiniStack sandbox operations (strictly loopback-only `127.0.0.1`).
pub trait MiniStackSandboxPort: Send + Sync {
    fn deploy_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxResourceOutcome>, PortError>>;

    fn teardown_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxResourceOutcome>, PortError>>;

    fn execute_console<'a>(
        &'a self,
        req: &'a SandboxConsoleRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<SandboxConsoleResponse, PortError>>;

    fn probe_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxProbeOutcome>, PortError>>;
}

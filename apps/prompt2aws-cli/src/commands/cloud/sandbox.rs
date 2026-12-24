//! `sandbox` CLI subcommand: strictly loopback-only MiniStack local sandbox operations
//! (`plan | deploy | teardown | console | simulate-hybrid`).

use clap::{Args, Subcommand, ValueEnum};
use p2a_application::{normalize_ministack_target, HybridSimulationRequest};
use p2a_ports::ministack_sandbox::{SandboxConsoleRequest, SandboxServiceKind};
use serde_json::Value;

use crate::commands::input::InputTargetArgs;
use crate::commands::output::load_document_with_global;
use crate::commands::output::run_cancellable_async;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

const DEFAULT_ENDPOINT: &str = p2a_application::DEFAULT_MINISTACK_ENDPOINT;
const DEFAULT_REGION: &str = p2a_application::DEFAULT_MINISTACK_REGION;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SandboxServiceKindArg {
    S3,
    Lambda,
    #[value(name = "dynamodb", alias = "dynamo-db")]
    DynamoDb,
    Sqs,
    Sns,
    #[value(name = "eventbridge", alias = "event-bridge")]
    EventBridge,
    Kinesis,
    #[value(name = "api-gateway", alias = "api_gateway")]
    ApiGateway,
    Iam,
    Kms,
    #[value(name = "secrets-manager", alias = "secrets_manager")]
    SecretsManager,
    Ssm,
    #[value(name = "cloudwatch-logs", alias = "cloudwatch_logs")]
    CloudWatchLogs,
}

impl SandboxServiceKindArg {
    pub const fn into_kind(self) -> SandboxServiceKind {
        match self {
            Self::S3 => SandboxServiceKind::S3,
            Self::Lambda => SandboxServiceKind::Lambda,
            Self::DynamoDb => SandboxServiceKind::DynamoDb,
            Self::Sqs => SandboxServiceKind::Sqs,
            Self::Sns => SandboxServiceKind::Sns,
            Self::EventBridge => SandboxServiceKind::EventBridge,
            Self::Kinesis => SandboxServiceKind::Kinesis,
            Self::ApiGateway => SandboxServiceKind::ApiGateway,
            Self::Iam => SandboxServiceKind::Iam,
            Self::Kms => SandboxServiceKind::Kms,
            Self::SecretsManager => SandboxServiceKind::SecretsManager,
            Self::Ssm => SandboxServiceKind::Ssm,
            Self::CloudWatchLogs => SandboxServiceKind::CloudWatchLogs,
        }
    }
}

#[derive(Debug, Args)]
pub struct SandboxPlanArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to plan (defaults to the first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct SandboxEndpointArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to target (defaults to the first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Loopback MiniStack HTTP endpoint (`127.0.0.1` / `localhost` / `[::1]` only).
    #[arg(long, default_value = DEFAULT_ENDPOINT)]
    pub endpoint: String,
    /// AWS region used when provisioning local MiniStack resources.
    #[arg(long, default_value = DEFAULT_REGION)]
    pub region: String,
    /// Optional cooperative deadline in milliseconds.
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct SandboxConsoleArgs {
    /// Local MiniStack service kind.
    #[arg(long, value_enum)]
    pub service: SandboxServiceKindArg,
    /// Resource name deployed in local MiniStack.
    #[arg(long)]
    pub resource: String,
    /// Console action identifier (e.g. `put_object`, `send_message`, `invoke_function`).
    #[arg(long)]
    pub action: String,
    /// Optional JSON payload string passed to the console action.
    #[arg(long)]
    pub payload: Option<String>,
    /// Loopback MiniStack HTTP endpoint (`127.0.0.1` / `localhost` / `[::1]` only).
    #[arg(long, default_value = DEFAULT_ENDPOINT)]
    pub endpoint: String,
    /// AWS region.
    #[arg(long, default_value = DEFAULT_REGION)]
    pub region: String,
    /// Optional cooperative deadline in milliseconds.
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct SandboxHybridArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to simulate (defaults to the first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Loopback MiniStack HTTP endpoint (`127.0.0.1` / `localhost` / `[::1]` only).
    #[arg(long, default_value = DEFAULT_ENDPOINT)]
    pub endpoint: String,
    /// AWS region.
    #[arg(long, default_value = DEFAULT_REGION)]
    pub region: String,
    /// Deterministic simulation RNG seed.
    #[arg(long, default_value_t = 42)]
    pub seed: u64,
    /// Initial synthetic request count.
    #[arg(long, default_value_t = 200)]
    pub requests: u32,
    /// Maximum discrete events budget.
    #[arg(long, default_value_t = 50_000)]
    pub max_events: u64,
    /// Optional comma-separated node IDs to probe (empty = all supported deployed nodes).
    #[arg(long)]
    pub nodes: Option<String>,
    /// Optional cooperative deadline in milliseconds.
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum SandboxCommands {
    /// Offline plan mapping architecture diagram nodes to local MiniStack sandbox resources.
    Plan(SandboxPlanArgs),
    /// Idempotently deploy supported nodes to local MiniStack (strictly loopback-only).
    Deploy(SandboxEndpointArgs),
    /// Tear down supported nodes from local MiniStack (strictly loopback-only).
    Teardown(SandboxEndpointArgs),
    /// Execute an interactive Mini-Console action against a local MiniStack resource.
    Console(SandboxConsoleArgs),
    /// Probe local MiniStack latency and run a hybrid bounded discrete-event simulation.
    #[command(name = "simulate-hybrid")]
    SimulateHybrid(SandboxHybridArgs),
}

fn parse_payload(raw: Option<&str>) -> Result<Value, CliFailure> {
    match raw {
        None => Ok(serde_json::json!({})),
        Some(text) if text.trim().is_empty() => Ok(serde_json::json!({})),
        Some(text) => serde_json::from_str(text)
            .map_err(|err| CliFailure::usage(format!("invalid --payload JSON: {err}"))),
    }
}

pub fn run_sandbox(
    command: SandboxCommands,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    match command {
        SandboxCommands::Plan(args) => {
            let input_target = args.target.resolve()?;
            let doc = load_document_with_global(input_target, global)?;
            let runtime = composition_builders::build_compute_runtime(global)?;
            let report = runtime
                .read_services()
                .plan_ministack_sandbox(&doc, args.page.as_deref())
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if args.json {
                let pretty = serde_json::to_string_pretty(&report)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "MiniStack sandbox plan: page='{}' supported={} unsupported={}",
                    report.page_id,
                    report.supported.len(),
                    report.unsupported.len()
                );
                for item in &report.supported {
                    println!(
                        "  + [{}] {} -> {} ({})",
                        item.service_kind.as_str(),
                        item.node_id,
                        item.resource_name,
                        item.label
                    );
                }
            }
            Ok(())
        }
        SandboxCommands::Deploy(args) => {
            let input_target = args.target.resolve()?;
            let doc = load_document_with_global(input_target, global)?;
            let runtime = composition_builders::build_sandbox_runtime(global)?;
            let (raw_endpoint, region) =
                normalize_ministack_target(Some(&args.endpoint), Some(&args.region));
            let endpoint = runtime
                .services()
                .cloud_pricing()
                .validate_loopback_http_endpoint(&raw_endpoint)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            let (report, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
                let services = runtime.services();
                let doc_ref = &doc;
                let page_ref = args.page.as_deref();
                let endpoint_ref = &endpoint;
                let region_ref = &region;
                async move {
                    services
                        .cloud_pricing()
                        .deploy_ministack_sandbox(
                            doc_ref,
                            page_ref,
                            endpoint_ref,
                            region_ref,
                            cancel.as_ref(),
                        )
                        .await
                }
            })?;
            if args.json {
                let pretty = serde_json::to_string_pretty(&report)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "MiniStack sandbox deploy ({}): deployed={} failed={} unsupported={}",
                    report.endpoint,
                    report.deployed_count,
                    report.failed_count,
                    report.unsupported_count
                );
            }
            Ok(())
        }
        SandboxCommands::Teardown(args) => {
            let input_target = args.target.resolve()?;
            let doc = load_document_with_global(input_target, global)?;
            let runtime = composition_builders::build_sandbox_runtime(global)?;
            let (raw_endpoint, region) =
                normalize_ministack_target(Some(&args.endpoint), Some(&args.region));
            let endpoint = runtime
                .services()
                .cloud_pricing()
                .validate_loopback_http_endpoint(&raw_endpoint)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            let (report, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
                let services = runtime.services();
                let doc_ref = &doc;
                let page_ref = args.page.as_deref();
                let endpoint_ref = &endpoint;
                let region_ref = &region;
                async move {
                    services
                        .cloud_pricing()
                        .teardown_ministack_sandbox(
                            doc_ref,
                            page_ref,
                            endpoint_ref,
                            region_ref,
                            cancel.as_ref(),
                        )
                        .await
                }
            })?;
            if args.json {
                let pretty = serde_json::to_string_pretty(&report)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "MiniStack sandbox teardown ({}): deleted={} failed={} unsupported={}",
                    report.endpoint,
                    report.deployed_count,
                    report.failed_count,
                    report.unsupported_count
                );
            }
            Ok(())
        }
        SandboxCommands::Console(args) => {
            let service_kind = args.service.into_kind();
            if !service_kind.has_console() {
                return Err(CliFailure::runtime(format!(
                    "UNSUPPORTED_SERVICE: Mini-Console is not available for service '{}'",
                    service_kind.as_str()
                )));
            }
            if args.resource.trim().is_empty() {
                return Err(CliFailure::usage("--resource must not be empty"));
            }
            let payload = parse_payload(args.payload.as_deref())?;
            let runtime = composition_builders::build_sandbox_runtime(global)?;
            let (raw_endpoint, region) =
                normalize_ministack_target(Some(&args.endpoint), Some(&args.region));
            let endpoint = runtime
                .services()
                .cloud_pricing()
                .validate_loopback_http_endpoint(&raw_endpoint)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            let req = SandboxConsoleRequest {
                endpoint,
                region,
                service_kind,
                resource_name: args.resource,
                action: args.action,
                payload,
            };
            let (resp, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
                let services = runtime.services();
                let req_ref = &req;
                async move {
                    services
                        .cloud_pricing()
                        .execute_ministack_console(req_ref, cancel.as_ref())
                        .await
                }
            })?;
            if args.json {
                let pretty = serde_json::to_string_pretty(&resp)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "MiniStack console ok={} status={} latency={}ms: {}",
                    resp.ok, resp.status_code, resp.latency_ms, resp.message
                );
            }
            Ok(())
        }
        SandboxCommands::SimulateHybrid(args) => {
            let input_target = args.target.resolve()?;
            let doc = load_document_with_global(input_target, global)?;
            let runtime = composition_builders::build_sandbox_runtime(global)?;
            let (raw_endpoint, region) =
                normalize_ministack_target(Some(&args.endpoint), Some(&args.region));
            let endpoint = runtime
                .services()
                .cloud_pricing()
                .validate_loopback_http_endpoint(&raw_endpoint)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            let node_ids: Vec<String> = args
                .nodes
                .as_deref()
                .map(|s| {
                    s.split(',')
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let req = HybridSimulationRequest {
                page_id: args.page,
                endpoint,
                region,
                seed: Some(args.seed),
                initial_requests: Some(args.requests),
                max_events: Some(args.max_events),
                node_ids,
            };
            let (outcome, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
                let services = runtime.services();
                let doc_ref = &doc;
                let req_ref = &req;
                async move {
                    services
                        .cloud_pricing()
                        .simulate_hybrid_with_ministack(doc_ref, req_ref, cancel.as_ref())
                        .await
                }
            })?;
            if args.json {
                let pretty = serde_json::to_string_pretty(&outcome)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "MiniStack hybrid simulation: probes={} reachable={} events={} p50={}ms",
                    outcome.probes.len(),
                    outcome.probes.iter().filter(|p| p.reachable).count(),
                    outcome.simulation.metrics["events_processed"],
                    outcome.simulation.metrics["p50_latency_ms"]
                );
            }
            Ok(())
        }
    }
}

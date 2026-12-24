//! `simulate` CLI subcommand (`CLI-0`, `CLI-5`).

use clap::{Args, ValueEnum};
use p2a_application::{build_simulation_config, ApplicationError, SimulationConfigInput};

use crate::commands::cloud::tables::print_simulation_tables;
use crate::commands::formatting::format_sim_status;
use crate::commands::input::InputTargetArgs;
use crate::commands::output::load_document_with_global;
use crate::commands::output::run_cancellable_async;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum SimulationRoutingModeArg {
    #[default]
    #[value(name = "fan-out", alias = "fan_out")]
    FanOut,
    #[value(name = "single-path", alias = "single_path")]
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

#[derive(Debug, Args)]
pub struct SimulateArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to simulate (defaults to first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Deterministic RNG seed.
    #[arg(long, default_value_t = 42)]
    pub seed: u64,
    /// Maximum discrete events budget (1..=500000).
    #[arg(long, default_value_t = 50_000)]
    pub max_events: u64,
    /// Number of synthetic requests to inject.
    #[arg(long, default_value_t = 200)]
    pub requests: u32,
    /// Optional arrival rate in requests per second (Simulation v2).
    #[arg(long)]
    pub rps: Option<f64>,
    /// Optional burst traffic multiplier (`>= 1.0`, Simulation v2).
    #[arg(long)]
    pub burst: Option<f64>,
    /// Routing mode for multi-edge fan-out (`fan-out` | `single-path`, Simulation v2).
    #[arg(long, value_enum, default_value_t = SimulationRoutingModeArg::FanOut)]
    pub routing_mode: SimulationRoutingModeArg,
    /// Include observability/control-flow edges during simulation (Simulation v2).
    #[arg(long)]
    pub include_control_flow: bool,
    /// Optional cooperative deadline in milliseconds (`exit 130` on timeout).
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit JSON SimulationRun report.
    #[arg(long)]
    pub json: bool,
}

pub fn run_simulate(
    args: SimulateArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let sim_cfg = build_simulation_config(SimulationConfigInput {
        page_id: args.page,
        seed: Some(args.seed),
        initial_requests: Some(args.requests),
        max_events: Some(args.max_events),
        target_rps: args.rps,
        burst_multiplier: args.burst,
        include_control_flow: args.include_control_flow,
        routing_mode: Some(args.routing_mode.as_str().to_string()),
        node_overrides: Default::default(),
    })
    .map_err(|err| match err {
        ApplicationError::InvalidInput { message, .. } => CliFailure::usage(message),
        other => CliFailure::runtime(format!("invalid simulation config: {other}")),
    })?;
    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let runtime = composition_builders::build_compute_runtime(global)?;

    let (outcome, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
        let simulation = runtime.read_services().to_owned_reader();
        let doc_owned = doc.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                simulation.simulate_architecture(
                    &doc_owned,
                    &sim_cfg,
                    Default::default(),
                    cancel.as_ref(),
                )
            })
            .await
            .map_err(|err| ApplicationError::InvalidInput {
                code: "SIMULATION_TASK_FAILED",
                message: format!("simulation task join error: {err}"),
            })?
        }
    })?;
    let run = outcome.run;
    if args.json {
        let pretty = serde_json::to_string_pretty(&run)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Simulation {} status={} events={} p50={}ms p95={}ms errors={}",
            run.run_id,
            format_sim_status(run.status),
            run.metrics["events_processed"],
            run.metrics["p50_latency_ms"],
            run.metrics["p95_latency_ms"],
            run.metrics["errors"]
        );
        print_simulation_tables(&run);
    }
    Ok(())
}

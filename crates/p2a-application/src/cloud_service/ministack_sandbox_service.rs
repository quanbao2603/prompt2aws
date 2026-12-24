//! Pure-core application service for the strictly loopback-confined MiniStack local sandbox:
//! node-to-sandbox-service planning, deploy/teardown orchestration, interactive console dispatch,
//! and hybrid simulation merging real probed loopback latency into `p2a-simulation`.
//!
//! Zero OS, network, clock, or runtime dependencies (Gate 1 pure core).

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_ports::ministack_sandbox::{
    MiniStackSandboxPort, SandboxConsoleRequest, SandboxConsoleResponse, SandboxDeployRequest,
    SandboxDeployStatus, SandboxProbeOutcome, SandboxResourceOutcome, SandboxResourceSpec,
    SandboxServiceKind,
};
use p2a_ports::CancellationCheck;
use p2a_schema::model::{ArchitectureDocument, ArchitecturePage, Node, NodeSimProfile};
use p2a_schema::profiles::SimulationMode;
use p2a_validator::ValidatorOptions;
use serde::{Deserialize, Serialize};

use crate::render_export::simulation_service::{
    SimulationOutcome, SimulationProvenance, SimulationService,
};
use crate::ApplicationError;

/// Default loopback endpoint for the local MiniStack sandbox.
pub const DEFAULT_MINISTACK_ENDPOINT: &str = "http://127.0.0.1:4566";
/// Default AWS region used for local MiniStack sandbox requests.
pub const DEFAULT_MINISTACK_REGION: &str = "us-east-1";

/// Normalizes optional MiniStack endpoint/region inputs to trimmed non-empty values with defaults.
pub fn normalize_ministack_target(
    endpoint: Option<&str>,
    region: Option<&str>,
) -> (String, String) {
    let endpoint = endpoint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MINISTACK_ENDPOINT)
        .to_string();
    let region = region
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MINISTACK_REGION)
        .to_string();
    (endpoint, region)
}

/// Plan report mapping diagram nodes to supported vs unsupported local MiniStack sandbox resources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MiniStackPlanReport {
    pub page_id: String,
    pub supported: Vec<SandboxResourceSpec>,
    pub unsupported: Vec<SandboxResourceOutcome>,
}

/// Deploy or teardown report combining sandbox port outcomes with unsupported nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MiniStackDeployReport {
    pub page_id: String,
    pub endpoint: String,
    pub region: String,
    pub outcomes: Vec<SandboxResourceOutcome>,
    pub deployed_count: usize,
    pub failed_count: usize,
    pub unsupported_count: usize,
}

/// Request to run a hybrid simulation using live MiniStack loopback probes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HybridSimulationRequest {
    pub page_id: Option<String>,
    pub endpoint: String,
    pub region: String,
    pub seed: Option<u64>,
    pub initial_requests: Option<u32>,
    pub max_events: Option<u64>,
    #[serde(default)]
    pub node_ids: Vec<String>,
}

/// Result of a MiniStack-assisted hybrid simulation run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HybridSimulationOutcome {
    pub probes: Vec<SandboxProbeOutcome>,
    pub simulation: p2a_schema::profiles::SimulationRun,
    pub provenance: SimulationProvenance,
}

fn sanitize_resource_name(doc_id: &str, node_id: &str) -> String {
    let doc_prefix: String = doc_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    let raw = if doc_prefix.is_empty() {
        format!("node-{node_id}")
    } else {
        format!("{doc_prefix}-{node_id}")
    };
    let mut clean = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            clean.push(c);
            prev_dash = false;
        } else if !prev_dash {
            clean.push('-');
            prev_dash = true;
        }
    }
    let trimmed = clean.trim_matches('-');
    let base = if trimmed.is_empty() {
        "p2a-node".to_string()
    } else {
        format!("p2a-{trimmed}")
    };
    base.chars()
        .take(60)
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn match_service_kind(node: &Node) -> Option<SandboxServiceKind> {
    let slug = node
        .catalog_ref
        .as_ref()
        .map(|r| r.slug.to_ascii_lowercase())
        .unwrap_or_default();
    let label = format!("{} {}", node.id, node.label).to_ascii_lowercase();
    let hay = format!("{slug} {label}").replace(['-', '_'], " ");

    // Alarms, global edge distributions, and ring wrappers are not MiniStack local emulation resources.
    if hay.contains("alarm")
        || hay.contains("cloudfront")
        || hay.contains("route 53")
        || hay.contains("route53")
        || (hay.contains("ring") && !hay.contains("elastic load balancing"))
    {
        return None;
    }
    let checks: &[(&[&str], SandboxServiceKind)] = &[
        (
            &["eventbridge", "event bridge"],
            SandboxServiceKind::EventBridge,
        ),
        (&["dynamodb", "dynamo db"], SandboxServiceKind::DynamoDb),
        (
            &["cloudwatch logs", "cw logs", "log group"],
            SandboxServiceKind::CloudWatchLogs,
        ),
        (
            &["api gateway", "apigateway", "apigw"],
            SandboxServiceKind::ApiGateway,
        ),
        (
            &["secrets manager", "secretsmanager"],
            SandboxServiceKind::SecretsManager,
        ),
        (
            &["systems manager", "ssm", "parameter store"],
            SandboxServiceKind::Ssm,
        ),
        (&["lambda"], SandboxServiceKind::Lambda),
        (&["kinesis"], SandboxServiceKind::Kinesis),
        (&["simple notification", "sns"], SandboxServiceKind::Sns),
        (&["simple queue", "sqs"], SandboxServiceKind::Sqs),
        (&["simple storage", "s3", "bucket"], SandboxServiceKind::S3),
        (&["identity and access", "iam"], SandboxServiceKind::Iam),
        (&["kms", "key management"], SandboxServiceKind::Kms),
    ];
    for (needles, kind) in checks {
        if needles.iter().any(|n| hay.contains(n)) {
            return Some(*kind);
        }
    }
    None
}

fn select_page<'a>(
    doc: &'a ArchitectureDocument,
    page_id: Option<&str>,
) -> Result<&'a ArchitecturePage, ApplicationError> {
    if let Some(pid) = page_id.map(str::trim).filter(|s| !s.is_empty()) {
        return doc.pages.iter().find(|p| p.id == pid).ok_or_else(|| {
            ApplicationError::PageNotFound {
                page_id: pid.to_string(),
            }
        });
    }
    doc.pages
        .first()
        .ok_or_else(|| ApplicationError::InvalidInput {
            code: "EMPTY_DOCUMENT",
            message: "document has no pages to map to MiniStack sandbox".to_string(),
        })
}

/// Maps diagram nodes on the target page into local MiniStack sandbox specs and unsupported items.
pub fn plan_ministack_resources(
    doc: &ArchitectureDocument,
    page_id: Option<&str>,
    _catalog: &CatalogRegistry,
) -> Result<MiniStackPlanReport, ApplicationError> {
    let page = select_page(doc, page_id)?;
    let mut supported = Vec::new();
    let mut unsupported = Vec::new();
    let mut used_names = BTreeSet::new();

    for node in &page.topology.nodes {
        let resource_name = sanitize_resource_name(&doc.meta.id, &node.id);
        match match_service_kind(node) {
            Some(service_kind) => {
                let mut unique = resource_name.clone();
                let mut idx = 2usize;
                while !used_names.insert(unique.clone()) {
                    unique = format!("{resource_name}-{idx}");
                    idx = idx.saturating_add(1);
                }
                let mut config = BTreeMap::new();
                config.insert(
                    "page_id".to_string(),
                    serde_json::Value::String(page.id.clone()),
                );
                supported.push(SandboxResourceSpec {
                    node_id: node.id.clone(),
                    label: node.label.clone(),
                    service_kind,
                    resource_name: unique,
                    config,
                });
            }
            None => {
                unsupported.push(SandboxResourceOutcome {
                    node_id: node.id.clone(),
                    label: node.label.clone(),
                    service_kind: None,
                    resource_name: resource_name.clone(),
                    status: SandboxDeployStatus::Unsupported,
                    endpoint_ref: None,
                    message: format!(
                        "'{}' is outside MiniStack's 13 local emulation services (simulated locally with defaults)",
                        node.label
                    ),
                    duration_ms: 0,
                });
            }
        }
    }

    Ok(MiniStackPlanReport {
        page_id: page.id.clone(),
        supported,
        unsupported,
    })
}

/// Deploys all supported diagram nodes to the local loopback MiniStack sandbox (idempotent).
pub async fn deploy_diagram_to_ministack(
    doc: &ArchitectureDocument,
    page_id: Option<&str>,
    endpoint: &str,
    region: &str,
    catalog: &CatalogRegistry,
    sandbox: &dyn MiniStackSandboxPort,
    cancel: &dyn CancellationCheck,
) -> Result<MiniStackDeployReport, ApplicationError> {
    let plan = plan_ministack_resources(doc, page_id, catalog)?;
    let mut outcomes = if plan.supported.is_empty() {
        Vec::new()
    } else {
        let req = SandboxDeployRequest {
            endpoint: endpoint.to_string(),
            region: region.to_string(),
            resources: plan.supported,
        };
        sandbox
            .deploy_resources(&req, cancel)
            .await
            .map_err(ApplicationError::Port)?
    };
    let unsupported_count = plan.unsupported.len();
    outcomes.extend(plan.unsupported);
    Ok(build_deploy_report(
        plan.page_id,
        endpoint,
        region,
        outcomes,
        unsupported_count,
    ))
}

/// Tears down all supported diagram nodes from the local loopback MiniStack sandbox.
pub async fn teardown_diagram_from_ministack(
    doc: &ArchitectureDocument,
    page_id: Option<&str>,
    endpoint: &str,
    region: &str,
    catalog: &CatalogRegistry,
    sandbox: &dyn MiniStackSandboxPort,
    cancel: &dyn CancellationCheck,
) -> Result<MiniStackDeployReport, ApplicationError> {
    let plan = plan_ministack_resources(doc, page_id, catalog)?;
    let mut outcomes = if plan.supported.is_empty() {
        Vec::new()
    } else {
        let req = SandboxDeployRequest {
            endpoint: endpoint.to_string(),
            region: region.to_string(),
            resources: plan.supported,
        };
        sandbox
            .teardown_resources(&req, cancel)
            .await
            .map_err(ApplicationError::Port)?
    };
    let unsupported_count = plan.unsupported.len();
    outcomes.extend(plan.unsupported);
    Ok(build_deploy_report(
        plan.page_id,
        endpoint,
        region,
        outcomes,
        unsupported_count,
    ))
}

fn build_deploy_report(
    page_id: String,
    endpoint: &str,
    region: &str,
    outcomes: Vec<SandboxResourceOutcome>,
    unsupported_count: usize,
) -> MiniStackDeployReport {
    let deployed_count = outcomes
        .iter()
        .filter(|o| {
            matches!(
                o.status,
                SandboxDeployStatus::Deployed | SandboxDeployStatus::AlreadyExists
            )
        })
        .count();
    let failed_count = outcomes
        .iter()
        .filter(|o| o.status == SandboxDeployStatus::Failed)
        .count();
    MiniStackDeployReport {
        page_id,
        endpoint: endpoint.to_string(),
        region: region.to_string(),
        outcomes,
        deployed_count,
        failed_count,
        unsupported_count,
    }
}

/// Dispatches an interactive Mini-Console action through the sandbox port.
pub async fn execute_ministack_console(
    req: &SandboxConsoleRequest,
    sandbox: &dyn MiniStackSandboxPort,
    cancel: &dyn CancellationCheck,
) -> Result<SandboxConsoleResponse, ApplicationError> {
    sandbox
        .execute_console(req, cancel)
        .await
        .map_err(ApplicationError::Port)
}

/// Probes deployed MiniStack resources and runs a bounded hybrid simulation applying real
/// measured loopback latency / failure overrides into `p2a-simulation`.
pub async fn simulate_hybrid_with_ministack(
    doc: &ArchitectureDocument,
    req: &HybridSimulationRequest,
    catalog: &CatalogRegistry,
    simulation: &SimulationService,
    sandbox: &dyn MiniStackSandboxPort,
    cancel: &dyn CancellationCheck,
) -> Result<HybridSimulationOutcome, ApplicationError> {
    let plan = plan_ministack_resources(doc, req.page_id.as_deref(), catalog)?;
    let selected_set: BTreeSet<&str> = req.node_ids.iter().map(String::as_str).collect();
    let resources: Vec<SandboxResourceSpec> = if selected_set.is_empty() {
        plan.supported
    } else {
        plan.supported
            .into_iter()
            .filter(|s| selected_set.contains(s.node_id.as_str()))
            .collect()
    };

    let probes = if resources.is_empty() {
        Vec::new()
    } else {
        let probe_req = SandboxDeployRequest {
            endpoint: req.endpoint.clone(),
            region: req.region.clone(),
            resources,
        };
        sandbox
            .probe_resources(&probe_req, cancel)
            .await
            .map_err(ApplicationError::Port)?
    };

    let mut config = crate::SimulationConfig {
        page_id: Some(plan.page_id.clone()),
        seed: req.seed.unwrap_or(42),
        initial_requests: req.initial_requests.unwrap_or(200).clamp(1, 50_000),
        max_events: req.max_events.unwrap_or(50_000).clamp(1, 500_000),
        mode: SimulationMode::MinistackHybrid,
        ..Default::default()
    };

    for probe in &probes {
        let mut profile = NodeSimProfile {
            enabled: None,
            latency_ms: None,
            failure_rate_pct: None,
            concurrency_limit: None,
            cache_hit_rate_pct: None,
            queue_max_depth: None,
            cold_start_enabled: None,
            requests_per_second: None,
            endpoints: Vec::new(),
        };
        if probe.reachable {
            profile.latency_ms = Some(probe.latency_ms.max(0.5));
        } else {
            profile.failure_rate_pct = Some(100.0);
        }
        config.node_overrides.insert(probe.node_id.clone(), profile);
    }

    let SimulationOutcome {
        provenance, run, ..
    } = simulation.simulate_architecture(doc, &config, ValidatorOptions::default(), cancel)?;

    Ok(HybridSimulationOutcome {
        probes,
        simulation: run,
        provenance,
    })
}

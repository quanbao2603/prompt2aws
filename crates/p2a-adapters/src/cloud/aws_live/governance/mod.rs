//! Read-only AWS governance adapters for Security Hub, Config, and Well-Architected Tool.

mod aws_config;
mod security_hub;
mod well_architected_tool;

use p2a_ports::{
    CancellationCheck, CloudGovernancePort, CloudTargetKind, LiveGovernanceReport,
    LiveGovernanceScanRequest, LiveGovernanceSource, LiveGovernanceSourceReport,
    LiveGovernanceSourceStatus, PortError, WaWorkloadSummary,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

use super::client::AwsLiveConfig;

#[derive(Clone)]
pub struct AwsLiveGovernanceAdapter {
    config: AwsLiveConfig,
}

impl std::fmt::Debug for AwsLiveGovernanceAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsLiveGovernanceAdapter")
            .field("region", &self.config.region)
            .field("profile", &self.config.profile)
            .finish()
    }
}

impl AwsLiveGovernanceAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self { config }
    }
}

fn source_status_for_error(error: &PortError) -> LiveGovernanceSourceStatus {
    match error.category {
        p2a_ports::PortErrorCategory::Auth => LiveGovernanceSourceStatus::AccessDenied,
        p2a_ports::PortErrorCategory::NotConfigured
        | p2a_ports::PortErrorCategory::CapabilityDisabled
        | p2a_ports::PortErrorCategory::NotSupported => LiveGovernanceSourceStatus::NotConfigured,
        _ => LiveGovernanceSourceStatus::Error,
    }
}

impl CloudGovernancePort for AwsLiveGovernanceAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn list_wa_workloads<'a>(
        &'a self,
        request: LiveGovernanceScanRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> p2a_ports::BoxFuture<'a, Result<Vec<WaWorkloadSummary>, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let mut config = self.config.clone();
            if request.profile.is_some() {
                config.profile = request.profile.clone();
            }
            let creds = config.resolve_creds_async().await?;
            let values =
                well_architected_tool::list_workloads(&config, &creds, &request, cancel).await?;
            Ok(values
                .into_iter()
                .filter_map(|value| {
                    let workload_id = value.get("WorkloadId").and_then(Value::as_str)?;
                    let workload_name = value.get("WorkloadName").and_then(Value::as_str)?;
                    Some(WaWorkloadSummary {
                        workload_id: workload_id.to_string(),
                        workload_name: workload_name.to_string(),
                        environment: value
                            .get("Environment")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        owner: value
                            .get("ReviewOwner")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    })
                })
                .collect())
        })
    }

    fn scan<'a>(
        &'a self,
        request: LiveGovernanceScanRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> p2a_ports::BoxFuture<'a, Result<LiveGovernanceReport, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let mut config = self.config.clone();
            if request.profile.is_some() {
                config.profile = request.profile.clone();
            }
            let mut sources = request.sources.clone();
            if sources.is_empty() {
                sources = LiveGovernanceScanRequest::default().sources;
            }
            let mut seen = BTreeSet::new();
            sources.retain(|source| seen.insert(*source));
            let mut source_reports = BTreeMap::new();
            let mut findings = Vec::new();
            let mut compliance_items = Vec::new();
            let mut partial_failures = Vec::new();
            let mut wa_summary = None;
            let creds = match config.resolve_creds_async().await {
                Ok(creds) => creds,
                Err(error) => {
                    let status = source_status_for_error(&error);
                    let message = error.to_string();
                    for source in &sources {
                        partial_failures.push(format!("{}: {message}", source.as_str()));
                        source_reports.insert(
                            source.as_str().to_string(),
                            LiveGovernanceSourceReport {
                                source: *source,
                                status: status.clone(),
                                findings: Vec::new(),
                                compliance_items: Vec::new(),
                                wa_summary: None,
                                error: Some(error.message.clone()),
                            },
                        );
                    }
                    return Ok(LiveGovernanceReport {
                        target_kind: CloudTargetKind::AwsLive,
                        region: request.region,
                        source_reports,
                        findings,
                        compliance_items,
                        wa_summary,
                        partial_failures,
                        truncated_at_limit: false,
                    });
                }
            };

            for source in sources {
                if cancel.is_cancelled() {
                    return Err(PortError::cancelled());
                }
                let result = match source {
                    LiveGovernanceSource::SecurityHub => {
                        security_hub::scan(&config, &creds, &request, cancel).await
                    }
                    LiveGovernanceSource::AwsConfig => {
                        aws_config::scan(&config, &creds, &request, cancel).await
                    }
                    LiveGovernanceSource::WellArchitectedTool => {
                        well_architected_tool::scan(&config, &creds, &request, cancel).await
                    }
                };
                match result {
                    Ok(report) => {
                        findings.extend(report.findings.iter().cloned());
                        compliance_items.extend(report.compliance_items.iter().cloned());
                        if report.wa_summary.is_some() {
                            wa_summary = report.wa_summary.clone();
                        }
                        source_reports.insert(source.as_str().to_string(), report);
                    }
                    Err(error) => {
                        let status = source_status_for_error(&error);
                        partial_failures.push(format!("{}: {}", source.as_str(), error));
                        source_reports.insert(
                            source.as_str().to_string(),
                            LiveGovernanceSourceReport {
                                source,
                                status,
                                findings: Vec::new(),
                                compliance_items: Vec::new(),
                                wa_summary: None,
                                error: Some(error.message),
                            },
                        );
                    }
                }
            }

            let max = request.max_findings.max(1);
            let truncated_at_limit = findings.len() > max;
            findings.truncate(max);
            Ok(LiveGovernanceReport {
                target_kind: CloudTargetKind::AwsLive,
                region: request.region,
                source_reports,
                findings,
                compliance_items,
                wa_summary,
                partial_failures,
                truncated_at_limit,
            })
        })
    }
}

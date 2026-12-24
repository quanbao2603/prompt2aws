//! Outbound `CloudDiscoveryFactoryPort` and optional AWS Live pricing/logs port assembly.

use std::sync::{Arc, RwLock};

use p2a_ports::{
    AwsSsoAuthPort, BoxFuture, CancellationCheck, CloudDiscoveryFactoryPort, CloudDiscoveryPort,
    CloudDiscoveryTargetInfo, CloudDiscoveryTargetRequest, CloudGovernanceFactoryPort,
    CloudGovernancePort, CloudLogsPort, CloudPricingFactoryPort, CloudPricingPort,
    CloudPricingTargetRequest, CloudTargetKind, EntropySourcePort, MinistackHealthReport,
    PortError,
};
use p2a_security::OutboundNetPolicy;

use super::capabilities::{aws_live_capabilities, ministack_capabilities, mock_capabilities};
use super::ministack::MiniStackDiscoveryAdapter;
use super::mock_cloud::MockCloudDiscoveryAdapter;

/// Outbound `CloudDiscoveryFactoryPort` constructing AWS Live, MiniStack, and Mock discovery adapters.
#[derive(Debug, Default, Clone)]
pub struct DefaultCloudDiscoveryFactory {
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl DefaultCloudDiscoveryFactory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_policy_override(policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>) -> Self {
        Self { policy_override }
    }

    fn active_policy_override(&self) -> Option<OutboundNetPolicy> {
        self.policy_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Constructs a concrete [`CloudDiscoveryPort`] for the requested target, region, and optional profile.
pub fn build_cloud_discovery_by_target_with_profile(
    target: &str,
    region: &str,
    profile: Option<String>,
    ministack_endpoint: Option<&str>,
    policy_override: Option<OutboundNetPolicy>,
) -> Result<Box<dyn CloudDiscoveryPort>, PortError> {
    match target.trim().to_ascii_lowercase().as_str() {
        "aws" | "aws-live" => {
            #[cfg(feature = "aws-live")]
            {
                let mut cfg = super::aws_live::AwsLiveConfig::new(region, profile);
                if let Some(policy) = policy_override {
                    cfg = cfg.with_net_policy(policy);
                }
                Ok(Box::new(super::aws_live::AwsLiveDiscoveryAdapter::new(cfg)))
            }
            #[cfg(not(feature = "aws-live"))]
            {
                let _ = (profile, policy_override);
                Err(PortError::not_supported(
                    "live AWS discovery requires compiling with `--features aws-live`",
                ))
            }
        }
        "ministack" => Ok(Box::new(MockCloudDiscoveryAdapter::sample_ministack(
            region,
        ))),
        "ministack-live" => {
            let endpoint = ministack_endpoint.unwrap_or("http://127.0.0.1:4566");
            let adapter = match policy_override {
                Some(policy) => MiniStackDiscoveryAdapter::new_with_policy(endpoint, policy),
                None => MiniStackDiscoveryAdapter::new(endpoint),
            };
            Ok(Box::new(adapter))
        }
        "mock" | "aws-mock" | "" => Ok(Box::new(MockCloudDiscoveryAdapter::sample_aws(region))),
        other => Err(PortError::not_supported(format!(
            "unsupported discovery target '{other}'; expected aws | mock | ministack | ministack-live"
        ))),
    }
}

/// Optional `aws-live` pricing and CloudWatch Logs ports assembled at composition time.
pub struct OptionalAwsCloudPorts {
    pub pricing: Option<Arc<dyn CloudPricingPort>>,
    pub logs: Option<Arc<dyn CloudLogsPort>>,
    pub governance: Option<Arc<dyn CloudGovernancePort>>,
}

impl std::fmt::Debug for OptionalAwsCloudPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OptionalAwsCloudPorts")
            .field("has_pricing", &self.pricing.is_some())
            .field("has_logs", &self.logs.is_some())
            .field("has_governance", &self.governance.is_some())
            .finish()
    }
}

/// Builds optional `aws-live` pricing & CloudWatch Logs ports when compiled with `aws-live`.
pub fn build_optional_aws_cloud_ports(
    policy_override: &Arc<RwLock<Option<OutboundNetPolicy>>>,
) -> OptionalAwsCloudPorts {
    #[cfg(feature = "aws-live")]
    {
        let mut aws_cfg = super::aws_live::AwsLiveConfig::new("us-east-1", None);
        if let Some(policy) = policy_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            aws_cfg = aws_cfg.with_net_policy(policy);
        }
        OptionalAwsCloudPorts {
            pricing: Some(Arc::new(super::aws_live::AwsOnlinePricingAdapter::new(
                aws_cfg.clone(),
            ))),
            logs: Some(Arc::new(super::aws_live::AwsLiveLogsAdapter::new(
                aws_cfg.clone(),
            ))),
            governance: Some(Arc::new(super::aws_live::AwsLiveGovernanceAdapter::new(
                aws_cfg,
            ))),
        }
    }
    #[cfg(not(feature = "aws-live"))]
    {
        let _ = policy_override;
        OptionalAwsCloudPorts {
            pricing: None,
            logs: None,
            governance: None,
        }
    }
}

/// Builds optional `aws-live` AWS SSO OIDC auth port when compiled with `aws-live`.
pub fn build_optional_aws_sso_auth(
    policy_override: &Arc<RwLock<Option<OutboundNetPolicy>>>,
    entropy: Arc<dyn EntropySourcePort>,
) -> Option<Arc<dyn AwsSsoAuthPort>> {
    #[cfg(feature = "aws-live")]
    {
        Some(Arc::new(super::aws_live::AwsLiveSsoAuthAdapter::new(
            Arc::clone(policy_override),
            entropy,
        )) as Arc<dyn AwsSsoAuthPort>)
    }
    #[cfg(not(feature = "aws-live"))]
    {
        let _ = (policy_override, entropy);
        None
    }
}

impl CloudDiscoveryFactoryPort for DefaultCloudDiscoveryFactory {
    fn build_discovery(
        &self,
        req: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudDiscoveryPort>, PortError> {
        if matches!(
            req.target.trim().to_ascii_lowercase().as_str(),
            "aws" | "aws-live"
        ) {
            #[cfg(feature = "aws-live")]
            {
                let mut cfg = super::aws_live::AwsLiveConfig::new(&req.region, req.profile.clone());
                if let Some(policy) = self.active_policy_override() {
                    cfg = cfg.with_net_policy(policy);
                }
                if let Some(ref eph) = req.ephemeral_credentials {
                    cfg = cfg.with_credentials(
                        super::aws_live::AwsLiveSsoAuthAdapter::to_sigv4_credentials(eph),
                    );
                }
                return Ok(Arc::new(super::aws_live::AwsLiveDiscoveryAdapter::new(cfg)));
            }
        }
        let boxed = build_cloud_discovery_by_target_with_profile(
            &req.target,
            &req.region,
            req.profile.clone(),
            req.ministack_endpoint.as_deref(),
            self.active_policy_override(),
        )?;
        Ok(Arc::from(boxed))
    }

    fn supported_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        let aws_live = cfg!(feature = "aws-live");
        vec![
            CloudDiscoveryTargetInfo {
                target: "aws-live".to_string(),
                kind: CloudTargetKind::AwsLive,
                available: aws_live,
                supports_local: false,
                capabilities: aws_live_capabilities(),
                unavailable_reason: (!aws_live).then(|| {
                    "live AWS discovery requires compiling with `--features aws-live`".to_string()
                }),
            },
            local_target("ministack", CloudTargetKind::MiniStack),
            local_target("ministack-live", CloudTargetKind::MiniStack),
            local_target("mock", CloudTargetKind::Mock),
        ]
    }

    fn probe_ministack_endpoint<'a>(
        &'a self,
        endpoint: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<MinistackHealthReport, PortError>> {
        Box::pin(async move {
            let adapter = match self.active_policy_override() {
                Some(policy) => MiniStackDiscoveryAdapter::new_with_policy(endpoint, policy),
                None => MiniStackDiscoveryAdapter::new(endpoint),
            };
            adapter.probe_health(cancel).await
        })
    }
}

impl CloudGovernanceFactoryPort for DefaultCloudDiscoveryFactory {
    fn build_governance(
        &self,
        req: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudGovernancePort>, PortError> {
        match req.target.trim().to_ascii_lowercase().as_str() {
            "aws" | "aws-live" => {
                #[cfg(feature = "aws-live")]
                {
                    let mut config =
                        super::aws_live::AwsLiveConfig::new(&req.region, req.profile.clone());
                    if let Some(policy) = self.active_policy_override() {
                        config = config.with_net_policy(policy);
                    }
                    Ok(Arc::new(super::aws_live::AwsLiveGovernanceAdapter::new(
                        config,
                    )))
                }
                #[cfg(not(feature = "aws-live"))]
                {
                    Err(PortError::not_supported(
                        "live AWS governance requires compiling with `--features aws-live`",
                    ))
                }
            }
            other => Err(PortError::not_supported(format!(
                "unsupported governance target '{other}'; expected aws | aws-live"
            ))),
        }
    }
}

impl CloudPricingFactoryPort for DefaultCloudDiscoveryFactory {
    fn is_available(&self) -> bool {
        cfg!(feature = "aws-live")
    }

    fn build_pricing(
        &self,
        req: &CloudPricingTargetRequest,
    ) -> Result<Arc<dyn CloudPricingPort>, PortError> {
        #[cfg(feature = "aws-live")]
        {
            let mut cfg =
                super::aws_live::AwsLiveConfig::new(req.region.clone(), req.profile.clone());
            if let Some(ref ep) = req.endpoint_override {
                let trimmed = ep.trim();
                if !trimmed.is_empty() {
                    cfg = cfg.with_endpoint_override(trimmed);
                }
            }
            if let Some(policy) = self.active_policy_override() {
                cfg = cfg.with_net_policy(policy);
            }
            Ok(Arc::new(super::aws_live::AwsOnlinePricingAdapter::new(cfg)))
        }
        #[cfg(not(feature = "aws-live"))]
        {
            let _ = req;
            Err(PortError::not_supported(
                "online AWS pricing requires compiling with `--features aws-live`",
            ))
        }
    }
}

fn local_target(target: &str, kind: CloudTargetKind) -> CloudDiscoveryTargetInfo {
    let capabilities = match kind {
        CloudTargetKind::MiniStack => ministack_capabilities(),
        CloudTargetKind::Mock => mock_capabilities(),
        CloudTargetKind::AwsLive => aws_live_capabilities(),
    };
    CloudDiscoveryTargetInfo {
        target: target.to_string(),
        kind,
        available: true,
        supports_local: true,
        capabilities,
        unavailable_reason: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_target_uses_honest_mock_capabilities_not_aws_live() {
        let targets = DefaultCloudDiscoveryFactory::new().supported_targets();
        let mock = targets
            .iter()
            .find(|t| t.kind == CloudTargetKind::Mock)
            .unwrap_or_else(|| unreachable!());
        assert_eq!(mock.capabilities, mock_capabilities());
        assert_ne!(mock.capabilities, aws_live_capabilities());
        assert!(!mock.capabilities.contains_key("aurora"));
        assert!(!mock.capabilities.contains_key("waf"));
    }
}

//! Outbound `CloudDiscoveryFactoryPort` implementation (`P0-6`, `P1-3`).

use std::sync::Arc;

use p2a_adapters::cloud::{aws_live_capabilities, ministack_capabilities};
use p2a_ports::{
    CloudDiscoveryFactoryPort, CloudDiscoveryPort, CloudDiscoveryTargetInfo,
    CloudDiscoveryTargetRequest, CloudTargetKind, PortError,
};

use crate::wiring::build_cloud_discovery_by_target_with_profile;

/// Outbound `CloudDiscoveryFactoryPort` constructing AWS Live, MiniStack, and Mock discovery adapters.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultCloudDiscoveryFactory;

impl DefaultCloudDiscoveryFactory {
    pub fn new() -> Self {
        Self
    }
}

impl CloudDiscoveryFactoryPort for DefaultCloudDiscoveryFactory {
    fn build_discovery(
        &self,
        req: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudDiscoveryPort>, PortError> {
        let boxed = build_cloud_discovery_by_target_with_profile(
            &req.target,
            &req.region,
            req.profile.clone(),
            req.ministack_endpoint.as_deref(),
        )?;
        Ok(Arc::from(boxed))
    }

    fn supported_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        let aws_live_available = cfg!(feature = "aws-live");
        vec![
            CloudDiscoveryTargetInfo {
                target: "aws-live".to_string(),
                kind: CloudTargetKind::AwsLive,
                available: aws_live_available,
                supports_local: false,
                capabilities: aws_live_capabilities(),
                unavailable_reason: if aws_live_available {
                    None
                } else {
                    Some(
                        "live AWS discovery requires compiling with `--features aws-live`"
                            .to_string(),
                    )
                },
            },
            CloudDiscoveryTargetInfo {
                target: "ministack".to_string(),
                kind: CloudTargetKind::MiniStack,
                available: true,
                supports_local: true,
                capabilities: ministack_capabilities(),
                unavailable_reason: None,
            },
            CloudDiscoveryTargetInfo {
                target: "ministack-live".to_string(),
                kind: CloudTargetKind::MiniStack,
                available: true,
                supports_local: true,
                capabilities: ministack_capabilities(),
                unavailable_reason: None,
            },
            CloudDiscoveryTargetInfo {
                target: "mock".to_string(),
                kind: CloudTargetKind::Mock,
                available: true,
                supports_local: true,
                capabilities: aws_live_capabilities(),
                unavailable_reason: None,
            },
        ]
    }
}

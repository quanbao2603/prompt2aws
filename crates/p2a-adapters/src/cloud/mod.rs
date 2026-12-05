#[cfg(feature = "aws-live")]
pub mod aws_live;
pub mod capabilities;
pub mod ministack;
pub mod mock_cloud;
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
pub mod sigv4;

#[cfg(feature = "aws-live")]
pub use aws_live::{
    AwsLiveConfig, AwsLiveDiscoveryAdapter, AwsLiveLogsAdapter, AwsOnlinePricingAdapter,
};
pub use capabilities::{aws_live_capabilities, ministack_capabilities};
pub use ministack::MiniStackDiscoveryAdapter;
pub use mock_cloud::{MockCloudDiscoveryAdapter, MockCloudLogsAdapter};
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
pub use sigv4::{resolve_aws_credentials, AwsCredentials};

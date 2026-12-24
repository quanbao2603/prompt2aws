#[cfg(feature = "aws-live")]
pub mod aws_live;
pub mod capabilities;
pub mod discovery_factory;
pub mod ministack;
pub mod ministack_sandbox;
pub mod mock_cloud;
pub mod pricing_sync;
pub mod profile_discovery;

pub use crate::shared::aws_sigv4::{
    is_valid_aws_profile_name, list_aws_credential_profile_names_from_ini,
};
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
pub use crate::shared::aws_sigv4::{resolve_aws_credentials, AwsCredentials};
#[cfg(feature = "aws-live")]
pub use aws_live::{
    AwsLiveConfig, AwsLiveDiscoveryAdapter, AwsLiveGovernanceAdapter, AwsLiveLogsAdapter,
    AwsLiveSsoAuthAdapter, AwsOnlinePricingAdapter,
};
pub use capabilities::{aws_live_capabilities, ministack_capabilities, mock_capabilities};
pub use discovery_factory::{
    build_cloud_discovery_by_target_with_profile, build_optional_aws_cloud_ports,
    build_optional_aws_sso_auth, DefaultCloudDiscoveryFactory, OptionalAwsCloudPorts,
};
pub use ministack::MiniStackDiscoveryAdapter;
pub use ministack_sandbox::MiniStackSandboxAdapter;
pub use mock_cloud::{MockCloudDiscoveryAdapter, MockCloudLogsAdapter};
pub use pricing_sync::{
    compute_bulk_snapshot_hash, default_pricing_cache_dir, OfficialAwsBulkPricingSyncAdapter,
    AWS_PRICING_CSV_INDEX_URL, AWS_PRICING_INDEX_URL, AWS_PRICING_SNAPSHOT_FILENAME,
};
pub use profile_discovery::OsAwsProfileDiscovery;

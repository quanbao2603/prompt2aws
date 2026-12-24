//! Outbound provider adapters implementing `p2a-ports` traits (`AGENTS.md` §3.2 & §4).
//!
//! Adapters contain zero domain/AWS business logic: they translate port DTOs to provider
//! wire formats, enforce SSRF/timeout/size-limit/retryability contracts, and redact secrets.

pub mod ai;
pub mod catalog_sync;
pub mod clock;
pub mod cloud;
pub mod iac_sandbox;
pub mod release_update;
pub mod shared;

pub use ai::{
    classify_http_status, AiHttpConfig, DefaultAiProviderFactory, DefaultAiProviderProbe,
    GeminiAdapter, MockAiAdapter, OllamaAdapter, OpenAiAdapter, DEFAULT_CONNECT_TIMEOUT_SECS,
    DEFAULT_MAX_RETRIES, DEFAULT_TOTAL_TIMEOUT_SECS, MAX_PROVIDER_RESPONSE_BYTES,
};
pub use catalog_sync::{
    default_icon_cache_dir, load_catalog_from_dir, load_catalog_with_assets_from_dir,
    sync_official_aws_icons, sync_official_aws_icons_cancellable, write_staged_catalog,
    CatalogArchiveSyncAdapter, FsIconAssetResolver, IconSyncSummary, OfficialCatalogSyncAdapter,
    SvgAssetMap, GENERATED_CATALOG_FILENAME,
};
pub use clock::OsClock;
pub use cloud::{
    aws_live_capabilities, build_cloud_discovery_by_target_with_profile,
    build_optional_aws_cloud_ports, build_optional_aws_sso_auth, ministack_capabilities,
    DefaultCloudDiscoveryFactory, MiniStackDiscoveryAdapter, MiniStackSandboxAdapter,
    MockCloudDiscoveryAdapter, MockCloudLogsAdapter, OfficialAwsBulkPricingSyncAdapter,
    OptionalAwsCloudPorts, OsAwsProfileDiscovery,
};
pub use iac_sandbox::SandboxedIacCliValidator;
pub use release_update::{
    cleanup_staging_for_executable, cleanup_stale_staging_dirs, spawn_replacement_executable,
    GithubReleaseUpdateAdapter,
};

#[cfg(feature = "aws-live")]
pub use cloud::{
    resolve_aws_credentials, AwsCredentials, AwsLiveConfig, AwsLiveDiscoveryAdapter,
    AwsLiveGovernanceAdapter, AwsLiveLogsAdapter, AwsLiveSsoAuthAdapter, AwsOnlinePricingAdapter,
};

#[cfg(feature = "bedrock")]
pub use ai::BedrockAdapter;

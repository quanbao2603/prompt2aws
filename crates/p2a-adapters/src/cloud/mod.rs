//! Read-only cloud discovery and logs adapters (AWS Live, MiniStack, Mock).

pub mod capabilities;
pub mod ministack;
pub mod mock_cloud;

pub use capabilities::{aws_live_capabilities, ministack_capabilities};
pub use ministack::MiniStackDiscoveryAdapter;
pub use mock_cloud::{MockCloudDiscoveryAdapter, MockCloudLogsAdapter};

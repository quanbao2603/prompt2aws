//! Compatibility re-export forwarding catalog sync network calls to [`crate::shared::ureq_transport`]
//! so `p2a-adapters` maintains a strict 1-way module DAG (`cloud/` -> `shared/`, never `catalog_sync/`).

pub use crate::shared::ureq_transport::{
    build_pinned_ureq_agent, fetch_https_bounded, fetch_https_bounded_with_policy,
    fetch_with_policy_and_dns_bounded, fetch_with_policy_bounded, stream_with_policy_bounded,
    PinnedUreqResolver,
};

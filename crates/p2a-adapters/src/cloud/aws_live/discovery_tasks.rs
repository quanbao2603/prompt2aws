//! Bounded-parallel discoverer task execution.

use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{AtomicCancelFlag, CancellationCheck, PortError};
use tokio::sync::Semaphore;

use crate::shared::aws_sigv4::AwsCredentials;

use super::super::actions::{AwsResourceDiscoverer, DiscovererFetchContext, DiscovererTaskResult};
use super::super::client::AwsLiveConfig;
use super::super::wire::WireContext;

pub(super) const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);

pub(super) struct DiscovererTaskInput {
    pub(super) idx: usize,
    pub(super) discoverer: Arc<dyn AwsResourceDiscoverer>,
    pub(super) config: AwsLiveConfig,
    pub(super) creds: AwsCredentials,
    pub(super) region: String,
    pub(super) cap: usize,
    pub(super) started: Instant,
    pub(super) sem: Arc<Semaphore>,
    pub(super) cancel: Arc<AtomicCancelFlag>,
}

pub(super) async fn fetch_discoverer_task(input: DiscovererTaskInput) -> DiscovererTaskResult {
    let DiscovererTaskInput {
        idx,
        discoverer,
        config,
        creds,
        region,
        cap,
        started,
        sem,
        cancel,
    } = input;
    let Ok(_permit) = sem.acquire_owned().await else {
        return DiscovererTaskResult {
            idx,
            discoverer,
            output: Err(PortError::cancelled()),
            partial_failures: Vec::new(),
        };
    };
    if cancel.is_cancelled() {
        return DiscovererTaskResult {
            idx,
            discoverer,
            output: Err(PortError::cancelled()),
            partial_failures: Vec::new(),
        };
    }

    let wire = WireContext {
        config: &config,
        creds: &creds,
        region: &region,
    };
    let (output, partial_failures) = discoverer
        .fetch_pages(DiscovererFetchContext {
            wire,
            cap,
            started,
            cancel: cancel.as_ref(),
        })
        .await;
    DiscovererTaskResult {
        idx,
        discoverer,
        output,
        partial_failures,
    }
}

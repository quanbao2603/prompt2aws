//! Shared transport, retry/cancellation engine, and AWS SigV4 helpers used across
//! both `crate::ai` and `crate::cloud` without bidirectional module cycles (`S2-5`).

pub mod aws_sigv4;
pub mod http_client;
pub mod http_streaming;
pub mod http_transport;
pub mod retry_policy;
pub mod ureq_transport;

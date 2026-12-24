//! AWS Live read-only wire, governance, posture extract, and policy parity integration tests.

#![cfg(feature = "aws-live")]
#![allow(clippy::field_reassign_with_default, clippy::unwrap_used)]

mod aws_live_governance_wire_tests;
mod aws_live_posture_extract_tests;
mod aws_live_wire_tests;
mod aws_readonly_policy_parity;

//! Loopback runtime descriptor validation and workspace handoff target resolution (`S2-4`, `ADR-020`).

pub mod handoff_service;
pub mod model;

pub use handoff_service::{RuntimeHandoffService, WebHandoffTarget};
pub use model::*;

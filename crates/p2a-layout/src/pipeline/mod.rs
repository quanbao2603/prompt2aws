//! Layout pipeline stages: errors/result types, placement packing, pins, nudging, ranking, and quality audit.

#[cfg(feature = "debug-svg")]
pub mod debug_svg;
pub mod nudging;
pub mod pack;
pub mod pins;
pub mod quality;
pub mod shelf;

use serde::{Deserialize, Serialize};

use crate::error::LayoutError;

/// Resource limits and iteration budgets enforced by `p2a-layout` (AGENTS §12 / L8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LayoutLimits {
    pub max_containers: usize,
    pub max_nodes: usize,
    pub max_edges: usize,
    pub max_nesting_depth: usize,
    pub max_crossing_sweeps: usize,
    pub max_pin_push_multiplier: usize,
    pub max_router_cells: usize,
    pub max_astar_expansions_per_edge: usize,
    pub max_label_lines: usize,
    pub coord_bound: i32,
}

impl Default for LayoutLimits {
    fn default() -> Self {
        Self {
            max_containers: 256,
            max_nodes: 1_000,
            max_edges: 3_000,
            max_nesting_depth: 16,
            max_crossing_sweeps: 24,
            max_pin_push_multiplier: 8,
            max_router_cells: 120_000,
            max_astar_expansions_per_edge: 40_000,
            max_label_lines: 8,
            coord_bound: 1_000_000,
        }
    }
}

impl LayoutLimits {
    pub fn validate(&self) -> Result<(), LayoutError> {
        if self.coord_bound <= 0 || self.coord_bound > 500_000_000 {
            return Err(LayoutError::InvalidOptions {
                reason: "coord_bound must be in 1..=500_000_000",
            });
        }
        if self.max_label_lines == 0 {
            return Err(LayoutError::InvalidOptions {
                reason: "max_label_lines must be >= 1",
            });
        }
        if self.max_router_cells == 0 {
            return Err(LayoutError::InvalidOptions {
                reason: "max_router_cells must be >= 1",
            });
        }
        Ok(())
    }
}

/// Lightweight deterministic cancellation checker invoked across long loops.
pub struct CancelGuard<'a> {
    should_cancel: &'a dyn Fn() -> bool,
}

impl<'a> CancelGuard<'a> {
    pub fn new(should_cancel: &'a dyn Fn() -> bool) -> Self {
        Self { should_cancel }
    }

    pub fn check(&self) -> Result<(), LayoutError> {
        if (self.should_cancel)() {
            Err(LayoutError::Cancelled)
        } else {
            Ok(())
        }
    }
}

impl core::fmt::Debug for CancelGuard<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CancelGuard").finish_non_exhaustive()
    }
}

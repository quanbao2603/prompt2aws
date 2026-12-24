/**
 * Public canvas adapter barrel re-exporting pure Rust-to-ReactFlow projection,
 * Rust orthogonal edge geometry, and canonical `LayoutPatch` / `TopologyPatch` builders.
 */

export * from "./viewModel";
export * from "./rustEdgePath";
export * from "./patches/pinPatchBuilder";
export * from "./patches/topologyPatchBuilder";
export * from "./containerPresentation";
export * from "./patches/edgeWaypointBuilder";
export * from "./patches/clipboardSnapshot";
export type { AlignMode } from "./patches/clipboardAlign";
export type { EdgeChangesPayload, EdgeSemanticStylePayload } from "../api/types";

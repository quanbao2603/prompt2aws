/**
 * Public canvas adapter barrel re-exporting pure Rust-to-ReactFlow projection,
 * Rust orthogonal edge geometry, and canonical `LayoutPatch` / `TopologyPatch` builders.
 */

export * from "./viewModel";
export * from "./rustEdgePath";
export * from "./pinPatchBuilder";
export * from "./topologyPatchBuilder";
export * from "./containerPresentation";
export * from "./edgeWaypointBuilder";
export * from "./clipboardSnapshot";
export type { AlignMode } from "./clipboardAlign";
export type { EdgeChangesPayload, EdgeSemanticStylePayload } from "../api/types";

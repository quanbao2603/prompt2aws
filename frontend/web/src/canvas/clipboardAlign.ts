/**
 * Pure multi-select alignment (`LayoutPatch` only, zero topology mutation) and
 * RAM-only clipboard snapshot re-exports (server-side `duplicateElementsAtomic` owns cloning).
 */

export {
  buildAlignLayoutPatch,
  computeAlignLayoutOps,
  computeAlignLayoutResult,
  type AlignComputationResult,
  type AlignMode
} from "./alignDistribute";
export {
  captureClipboardSnapshot,
  dispatchCanvasClipboardShortcut,
  type CanvasClipboardSnapshot
} from "./clipboardSnapshot";

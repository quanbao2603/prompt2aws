import { useCallback, useEffect, useState } from "react";

import type { LocalCanvasApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  DiscoveryPreviewResponse,
  FindingAutoFixPreview,
  LayoutResult,
  WorkbenchTab
} from "../../api/types";
import type { PreviewDiffSets } from "../../canvas/layoutAdapter";
import type { CanvasPreviewOverlay } from "../../canvas/canvasStateTypes";
import type {
  AuxPreviewState,
  DriftCanvasPreviewRequest,
  PreviewActionContext,
  VersionPreviewSlot
} from "../actions/previewCoordinatorActions";
import type { useActiveDocumentState } from "../document/useActiveDocumentState";
import type { useAiArchitect } from "../ai/useAiArchitect";
import type { useConflictRecovery } from "../ai/useConflictRecovery";
import type { useMcpInbox } from "../useMcpInbox";

export type { DriftCanvasPreviewRequest, VersionPreviewSlot };

const mapPages = (doc: ArchitectureDocument, layouts: LayoutResult[]) =>
  (layouts.length ? layouts : doc.pages.map((p) => ({ page_id: p.id }))).map((l, i) => ({
    id: l.page_id,
    name: doc.pages.find((p) => p.id === l.page_id)?.name || `Page ${i + 1}`
  }));

const fallbackLayout = (doc: ArchitectureDocument): LayoutResult => ({
  page_id: doc.pages[0]?.id ?? "page_main",
  bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "",
  full_fingerprint: "",
  containers: {},
  nodes: {},
  edges: {}
});

let actionsCache: typeof import("../actions/previewCoordinatorActions") | null = null;
const loadPreviewActions = () =>
  actionsCache
    ? Promise.resolve(actionsCache)
    : import("../actions/previewCoordinatorActions").then((m) => (actionsCache = m));

export type PreviewCoordinatorDocSlice = Pick<
  ReturnType<typeof useActiveDocumentState>,
  "activeDocId" | "activeDoc" | "layout" | "revision" | "topoFp"
>;

export function usePreviewCoordinator(opts: {
  api: LocalCanvasApiPort;
  doc: PreviewCoordinatorDocSlice;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  triggerFit: () => void;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onApproveDiscoveredDoc: (doc: ArchitectureDocument) => Promise<boolean>;
  ai: ReturnType<typeof useAiArchitect>;
  mcpInbox: ReturnType<typeof useMcpInbox>;
  conflictRecovery: ReturnType<typeof useConflictRecovery>;
  previewOverlay: CanvasPreviewOverlay | undefined;
  setActiveTab: (tab: WorkbenchTab) => void;
}) {
  const {
    api, doc, busy, setBusy, triggerFit, refreshAll, showInfo, showError,
    onApproveDiscoveredDoc, ai, mcpInbox, conflictRecovery, previewOverlay, setActiveTab
  } = opts;
  const [aux, setAux] = useState<AuxPreviewState | null>(null);
  const [auxPageId, setAuxPageId] = useState("");
  const { clearMcpPreview } = mcpInbox;
  const { clearProposal } = ai;
  const { activeDocId, revision, topoFp } = doc;

  const clearNonAiMcp = useCallback(() => { setAux(null); setAuxPageId(""); }, []);
  const clearAllPreviews = useCallback(() => { clearProposal(); clearMcpPreview(); clearNonAiMcp(); }, [clearProposal, clearMcpPreview, clearNonAiMcp]);

  useEffect(() => { clearNonAiMcp(); }, [activeDocId, clearNonAiMcp]);
  useEffect(() => { if (ai.isVisualPreview) { clearMcpPreview(); clearNonAiMcp(); } }, [ai.isVisualPreview, clearMcpPreview, clearNonAiMcp]);
  useEffect(() => { if (mcpInbox.mcpPreview) clearNonAiMcp(); }, [mcpInbox.mcpPreview, clearNonAiMcp]);

  const openAux = useCallback((next: AuxPreviewState, pageId = "") => {
    clearAllPreviews();
    setAuxPageId(pageId);
    setAux(next);
    setActiveTab("canvas");
    triggerFit();
  }, [clearAllPreviews, setActiveTab, triggerFit]);

  const buildCtx = useCallback((): PreviewActionContext => ({
    api,
    activeDocId,
    revision,
    topoFp,
    busy,
    setBusy,
    triggerFit,
    refreshAll,
    showInfo,
    showError,
    clearNonAiMcp,
    setActiveTab,
    openAux,
    captureConflict: conflictRecovery.captureConflict
  }), [api, activeDocId, revision, topoFp, busy, setBusy, triggerFit, refreshAll, showInfo, showError, clearNonAiMcp, setActiveTab, openAux, conflictRecovery]);

  const handlePreviewAutofix = useCallback(async (preview: FindingAutoFixPreview) => {
    const mod = await loadPreviewActions();
    await mod.execPreviewAutofix(buildCtx(), preview);
  }, [buildCtx]);

  const handlePreviewDiscovery = useCallback((preview: DiscoveryPreviewResponse) => {
    const d = preview.proposed_document, t = d.pages[0]?.topology;
    openAux({
      document: d, layouts: preview.layout_preview ? [preview.layout_preview] : [],
      title: "Discovery Preview — Not saved yet",
      summary: `${t?.nodes?.length ?? 0} nodes · ${t?.containers?.length ?? 0} containers · ${preview.provenance?.region ?? "us-east-1"}`,
      approveLabel: "Approve & Save Discovery",
      onApprove: preview.requires_approval ? () => void onApproveDiscoveredDoc(d).then((ok) => ok !== false && setAux(null)) : undefined
    }, d.pages[0]?.id ?? "");
  }, [openAux, onApproveDiscoveredDoc]);

  const handlePreviewVersion = useCallback((slot: VersionPreviewSlot) => {
    openAux({
      document: slot.document, layouts: slot.layouts, diff: slot.diff, title: slot.label, summary: slot.summary,
      approveLabel: "Approve Restore", onApprove: () => void slot.onApprove().then(() => setAux(null))
    }, slot.layouts[0]?.page_id ?? slot.document.pages[0]?.id ?? "");
  }, [openAux]);

  const handlePreviewDriftToDiagram = useCallback(async (req: DriftCanvasPreviewRequest) => {
    const mod = await loadPreviewActions();
    await mod.execPreviewDriftToDiagram(buildCtx(), req);
  }, [buildCtx]);

  let previewDocument = doc.activeDoc, previewLayout = doc.layout, previewDiff: PreviewDiffSets | undefined, activePreviewOverlay: CanvasPreviewOverlay | undefined;

  if (ai.isVisualPreview && previewOverlay && ai.proposal?.proposed_document) {
    const pages = mapPages(ai.proposal.proposed_document, ai.proposal.page_layouts ?? []);
    previewDocument = ai.proposal.proposed_document;
    previewLayout = ai.previewLayout;
    previewDiff = ai.previewDiff;
    activePreviewOverlay = { ...previewOverlay, previewPages: pages, activePreviewPageId: ai.activePreviewPageId || pages[0]?.id, onSelectPreviewPage: ai.setActivePreviewPageId };
  } else if (mcpInbox.mcpPreviewOverlay && mcpInbox.mcpPreview) {
    previewDocument = mcpInbox.mcpPreview.proposed_document ?? null;
    previewLayout = mcpInbox.mcpPreviewLayout;
    previewDiff = mcpInbox.mcpPreviewDiff;
    activePreviewOverlay = mcpInbox.mcpPreviewOverlay;
  } else if (aux) {
    const pages = aux.layouts.length > 1 || aux.title?.startsWith("Version") ? mapPages(aux.document, aux.layouts) : undefined;
    previewDocument = aux.document;
    previewLayout = (auxPageId ? aux.layouts.find((l) => l.page_id === auxPageId) : undefined) ?? aux.layouts[0] ?? doc.layout ?? fallbackLayout(aux.document);
    previewDiff = aux.diff;
    activePreviewOverlay = {
      active: true, title: aux.title, summary: aux.summary, approveLabel: aux.approveLabel,
      busy, onApprove: aux.onApprove, onDiscard: clearNonAiMcp,
      ...(pages ? { previewPages: pages, activePreviewPageId: auxPageId || pages[0]?.id, onSelectPreviewPage: setAuxPageId } : {})
    };
  }

  return {
    previewDocument, previewLayout, previewDiff, activePreviewOverlay, isPreviewActive: Boolean(activePreviewOverlay?.active),
    handlePreviewAutofix, handlePreviewDiscovery, handlePreviewVersion, handlePreviewDriftToDiagram, clearNonAiMcp, clearAllPreviews
  };
}

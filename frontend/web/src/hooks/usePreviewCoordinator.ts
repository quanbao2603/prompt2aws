import { useCallback, useEffect, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { AiProposalDiff, ArchitectureDocument, DiscoveryPreviewResponse, FindingAutoFixPreview, LayoutResult, WorkbenchTab } from "../api/types";
import type { PreviewDiffSets } from "../canvas/layoutAdapter";

export interface DriftCanvasPreviewRequest {
  docId: string;
  revision: number;
  baseFp: string;
  proposalId: string;
  topologyPatch: unknown;
  approvalToken: unknown;
  summary?: string;
}

function toDiffSets(d?: AiProposalDiff | null): PreviewDiffSets | undefined {
  if (!d) return undefined;
  const s = (a?: string[]) => new Set(a ?? []);
  return {
    addedNodes: s(d.added_nodes), updatedNodes: new Set([...(d.updated_nodes ?? []), ...(d.moved_nodes ?? [])]), deletedNodes: s(d.deleted_nodes),
    addedContainers: s(d.added_containers), updatedContainers: s(d.updated_containers), deletedContainers: s(d.deleted_containers),
    addedEdges: s(d.added_edges), updatedEdges: s(d.updated_edges), deletedEdges: s(d.deleted_edges)
  };
}
import type { CanvasPreviewOverlay } from "../components/canvas/CanvasPreviewBanner";
import type { useActiveDocumentState } from "./useActiveDocumentState";
import type { useAiArchitect } from "./useAiArchitect";
import type { useConflictRecovery } from "./useConflictRecovery";
import type { useMcpInbox } from "./useMcpInbox";

export interface VersionPreviewSlot {
  versionId: string;
  label: string;
  summary?: string;
  document: ArchitectureDocument;
  layouts: LayoutResult[];
  diff?: PreviewDiffSets;
  onApprove: () => Promise<void>;
}

const mapPreviewPages = (doc: ArchitectureDocument, layouts: LayoutResult[]) =>
  (layouts.length ? layouts : doc.pages.map((p) => ({ page_id: p.id }))).map((l, i) => ({
    id: l.page_id,
    name: doc.pages.find((p) => p.id === l.page_id)?.name || `Page ${i + 1}`
  }));

const makeFallbackLayout = (doc: ArchitectureDocument): LayoutResult => ({
  page_id: doc.pages[0]?.id ?? "page_main", bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "", full_fingerprint: "", containers: {}, nodes: {}, edges: {}
});

interface AuxPreviewState {
  document: ArchitectureDocument;
  layouts: LayoutResult[];
  diff?: PreviewDiffSets;
  title?: string;
  summary?: string;
  approveLabel?: string;
  onApprove?: () => void;
}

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

  const handlePreviewAutofix = useCallback(async (preview: FindingAutoFixPreview) => {
    const { buildAutofixDiff, formatAutofixDelta } = await import("../canvas/autofixPreview");
    if (!preview.proposed_document) return;
    openAux({
      document: preview.proposed_document,
      layouts: preview.after_layout?.layouts ?? [],
      diff: buildAutofixDiff(preview),
      summary: `${formatAutofixDelta(preview.guardrail_preview?.cost_delta?.delta_monthly_usd ?? 0)} · ${preview.auto_fix.summary}`,
      onApprove: () =>
        void import("./documentMutationActions").then(({ execApproveAutofix }) =>
          execApproveAutofix({
            api, preview, activeDocId, revision, topoFp,
            clearAutofix: clearNonAiMcp, refreshAll, setBusy,
            showInfo, showError, captureConflict: conflictRecovery.captureConflict
          })
        )
    });
  }, [openAux, api, activeDocId, revision, topoFp, clearNonAiMcp, refreshAll, setBusy, showInfo, showError, conflictRecovery]);

  const handlePreviewDiscovery = useCallback((preview: DiscoveryPreviewResponse) => {
    const doc = preview.proposed_document, t = doc.pages[0]?.topology;
    openAux({
      document: doc, layouts: preview.layout_preview ? [preview.layout_preview] : [],
      title: "Discovery Preview — Not saved yet",
      summary: `${t?.nodes?.length ?? 0} nodes · ${t?.containers?.length ?? 0} containers · ${preview.provenance?.region ?? "us-east-1"}`,
      approveLabel: "Approve & Save Discovery",
      onApprove: preview.requires_approval ? () => void onApproveDiscoveredDoc(doc).then((ok) => ok !== false && setAux(null)) : undefined
    }, doc.pages[0]?.id ?? "");
  }, [openAux, onApproveDiscoveredDoc]);

  const handlePreviewVersion = useCallback((slot: VersionPreviewSlot) => {
    openAux({
      document: slot.document, layouts: slot.layouts, diff: slot.diff, title: slot.label, summary: slot.summary,
      approveLabel: "Approve Restore", onApprove: () => void slot.onApprove().then(() => setAux(null))
    }, slot.layouts[0]?.page_id ?? slot.document.pages[0]?.id ?? "");
  }, [openAux]);

  const handlePreviewDriftToDiagram = useCallback(async (req: DriftCanvasPreviewRequest) => {
    setBusy(true);
    try {
      const res = await api.previewDriftToDiagram(req.docId, req.topologyPatch);
      openAux({
        document: res.proposed_document,
        layouts: res.page_layouts,
        diff: toDiffSets(res.diff),
        title: "Drift Sync Preview (IaC -> Diagram)",
        summary: req.summary ?? res.diff?.patch_summary ?? "IaC -> Diagram proposal",
        approveLabel: "Approve & Apply Sync",
        onApprove: () => {
          setBusy(true);
          void api.applyDriftSync(req.docId, {
            direction: "iac_to_diagram",
            proposal_id: req.proposalId,
            expected_document_revision: req.revision,
            base_topology_fingerprint: req.baseFp,
            approval_token: req.approvalToken,
            request_id: `web-sync-${Date.now()}`
          }).then(async () => {
            clearNonAiMcp();
            await refreshAll(req.docId);
            showInfo("Synced IaC -> Diagram.");
          }).catch((err) => {
            if (!conflictRecovery.captureConflict(err, { source: "canvas_mutation", docId: req.docId, expectedRevision: req.revision })) showError(err);
          }).finally(() => setBusy(false));
        }
      }, res.page_layouts[0]?.page_id ?? res.proposed_document.pages[0]?.id ?? "");
    } catch (err) {
      showError(err);
    } finally {
      setBusy(false);
    }
  }, [api, openAux, setBusy, clearNonAiMcp, refreshAll, showInfo, showError, conflictRecovery]);

  let previewDocument = doc.activeDoc, previewLayout = doc.layout, previewDiff: PreviewDiffSets | undefined, activePreviewOverlay: CanvasPreviewOverlay | undefined;

  if (ai.isVisualPreview && previewOverlay && ai.proposal?.proposed_document) {
    const pages = mapPreviewPages(ai.proposal.proposed_document, ai.proposal.page_layouts ?? []);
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
    const pages = aux.layouts.length > 1 || aux.title?.startsWith("Version") ? mapPreviewPages(aux.document, aux.layouts) : undefined;
    previewDocument = aux.document;
    previewLayout = (auxPageId ? aux.layouts.find((l) => l.page_id === auxPageId) : undefined) ?? aux.layouts[0] ?? doc.layout ?? makeFallbackLayout(aux.document);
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

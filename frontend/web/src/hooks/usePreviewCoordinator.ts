import { useCallback, useEffect, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { ArchitectureDocument, DiscoveryPreviewResponse, FindingAutoFixPreview, LayoutResult, WorkbenchTab } from "../api/types";
import type { PreviewDiffSets } from "../canvas/layoutAdapter";
import type { CanvasPreviewOverlay } from "../components/canvas/CanvasPreviewBanner";
import type { useAiArchitect } from "./useAiArchitect";
import type { useConflictRecovery } from "./useConflictRecovery";
import type { useMcpInbox } from "./useMcpInbox";
import type { useWorkspaceDocs } from "./useWorkspaceDocs";

export interface VersionPreviewSlot {
  versionId: string;
  label: string;
  summary?: string;
  document: ArchitectureDocument;
  layouts: LayoutResult[];
  diff?: PreviewDiffSets;
  onApprove: () => Promise<void>;
}

const makeFallbackLayout = (doc: ArchitectureDocument): LayoutResult => ({
  page_id: doc.pages[0]?.id ?? "page_main", bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "", full_fingerprint: "", containers: {}, nodes: {}, edges: {}
});

export function usePreviewCoordinator(opts: {
  api: LocalCanvasApiPort;
  ws: ReturnType<typeof useWorkspaceDocs>;
  ai: ReturnType<typeof useAiArchitect>;
  mcpInbox: ReturnType<typeof useMcpInbox>;
  conflictRecovery: ReturnType<typeof useConflictRecovery>;
  previewOverlay: CanvasPreviewOverlay | undefined;
  setActiveTab: (tab: WorkbenchTab) => void;
}) {
  const { api, ws, ai, mcpInbox, conflictRecovery, previewOverlay, setActiveTab } = opts;
  const [autofixState, setAutofixState] = useState<{ preview: FindingAutoFixPreview; diff: PreviewDiffSets; summary: string } | null>(null);
  const [discoveryPreview, setDiscoveryPreview] = useState<DiscoveryPreviewResponse | null>(null);
  const [versionPreview, setVersionPreview] = useState<VersionPreviewSlot | null>(null);
  const [auxPageId, setAuxPageId] = useState("");
  const { clearMcpPreview } = mcpInbox;
  const { clearProposal } = ai;
  const { activeDocId, revision, topoFp, setBusy, setRedoStack, refreshAll, triggerFit, showInfo, showError, handleApproveDiscoveredDoc } = ws;

  const clearNonAiMcp = useCallback(() => { setAutofixState(null); setDiscoveryPreview(null); setVersionPreview(null); setAuxPageId(""); }, []);
  const clearAllPreviews = useCallback(() => { clearProposal(); clearMcpPreview(); clearNonAiMcp(); }, [clearProposal, clearMcpPreview, clearNonAiMcp]);

  useEffect(() => { clearNonAiMcp(); }, [activeDocId, clearNonAiMcp]);
  useEffect(() => { if (ai.isVisualPreview) { clearNonAiMcp(); clearMcpPreview(); } }, [ai.isVisualPreview, clearMcpPreview, clearNonAiMcp]);
  useEffect(() => { if (mcpInbox.mcpPreview) clearNonAiMcp(); }, [mcpInbox.mcpPreview, clearNonAiMcp]);

  const handlePreviewAutofix = useCallback(async (preview: FindingAutoFixPreview) => {
    clearProposal(); clearMcpPreview(); clearNonAiMcp();
    const { buildAutofixDiff, formatAutofixDelta } = await import("../canvas/autofixPreview");
    setAutofixState({ preview, diff: buildAutofixDiff(preview), summary: `${formatAutofixDelta(preview.guardrail_preview?.cost_delta?.delta_monthly_usd ?? 0)} · ${preview.auto_fix.summary}` });
    setActiveTab("canvas"); triggerFit();
  }, [clearProposal, clearMcpPreview, clearNonAiMcp, setActiveTab, triggerFit]);

  const handleApproveAutofix = useCallback(async () => {
    if (!autofixState) return;
    setBusy(true);
    try {
      const { commitAutofixPreview } = await import("../canvas/autofixPreview");
      const res = await commitAutofixPreview(api, autofixState.preview, activeDocId, revision, topoFp);
      setAutofixState(null); setRedoStack([]); await refreshAll(res.document.meta.id);
      showInfo(`Committed fix to "${res.document.meta.title}" (rev ${res.document.document_revision}).`);
    } catch (err) {
      if (!conflictRecovery.captureConflict(err, { source: "ai_commit", docId: activeDocId, expectedRevision: revision })) showError(err);
    } finally { setBusy(false); }
  }, [api, autofixState, conflictRecovery, activeDocId, revision, topoFp, setBusy, setRedoStack, refreshAll, showInfo, showError]);

  const handlePreviewDiscovery = useCallback((preview: DiscoveryPreviewResponse) => {
    clearProposal(); clearMcpPreview(); setAutofixState(null); setVersionPreview(null);
    setAuxPageId(preview.proposed_document.pages[0]?.id ?? "");
    setDiscoveryPreview(preview); setActiveTab("canvas"); triggerFit();
  }, [clearProposal, clearMcpPreview, setActiveTab, triggerFit]);

  const handleApproveDiscovery = useCallback(async () => {
    if (!discoveryPreview) return;
    const ok = await handleApproveDiscoveredDoc(discoveryPreview.proposed_document);
    if (ok !== false) setDiscoveryPreview(null);
  }, [discoveryPreview, handleApproveDiscoveredDoc]);

  const handlePreviewVersion = useCallback((slot: VersionPreviewSlot) => {
    clearProposal(); clearMcpPreview(); setAutofixState(null); setDiscoveryPreview(null);
    setAuxPageId(slot.layouts[0]?.page_id ?? slot.document.pages[0]?.id ?? "");
    setVersionPreview(slot); setActiveTab("canvas"); triggerFit();
  }, [clearProposal, clearMcpPreview, setActiveTab, triggerFit]);

  const autofixLayout = autofixState?.preview.after_layout?.layouts?.[0] ?? ws.layout;
  const autofixActive = Boolean(!ai.isVisualPreview && autofixState && autofixLayout && autofixState.preview.proposed_document);
  const mcpActive = Boolean(!ai.isVisualPreview && !autofixActive && mcpInbox.mcpPreviewOverlay);
  const discActive = Boolean(!ai.isVisualPreview && !autofixActive && !mcpActive && discoveryPreview);
  const verActive = Boolean(!ai.isVisualPreview && !autofixActive && !mcpActive && !discActive && versionPreview);

  const aiPages = (ai.proposal?.page_layouts?.length ? ai.proposal.page_layouts.map((l, i) => ({ id: l.page_id, name: ai.proposal?.proposed_document?.pages.find((p) => p.id === l.page_id)?.name || `Page ${i + 1}` })) : (ai.proposal?.proposed_document?.pages ?? []).map((p) => ({ id: p.id, name: p.name })));
  const verPages = versionPreview ? (versionPreview.layouts.length ? versionPreview.layouts.map((l, i) => ({ id: l.page_id, name: versionPreview.document.pages.find((p) => p.id === l.page_id)?.name || `Page ${i + 1}` })) : versionPreview.document.pages.map((p) => ({ id: p.id, name: p.name }))) : [];
  const discLayouts = discoveryPreview?.layout_preview ? [discoveryPreview.layout_preview] : [];
  const dPage = discoveryPreview?.proposed_document.pages[0];

  const activePreviewOverlay: CanvasPreviewOverlay | undefined = ai.isVisualPreview && previewOverlay
    ? { ...previewOverlay, previewPages: aiPages, activePreviewPageId: ai.activePreviewPageId || aiPages[0]?.id, onSelectPreviewPage: ai.setActivePreviewPageId }
    : autofixActive && autofixState
      ? { active: true, summary: autofixState.summary, busy: ws.busy, onApprove: () => void handleApproveAutofix(), onDiscard: () => setAutofixState(null) }
      : mcpActive ? mcpInbox.mcpPreviewOverlay
        : discActive && discoveryPreview
          ? { active: true, title: "Discovery Preview — Not saved yet", summary: `${dPage?.topology?.nodes?.length ?? 0} nodes · ${dPage?.topology?.containers?.length ?? 0} containers · ${discoveryPreview.provenance?.region ?? "us-east-1"}`, approveLabel: "Approve & Save Discovery", busy: ws.busy, onApprove: discoveryPreview.requires_approval ? () => void handleApproveDiscovery() : undefined, onDiscard: () => setDiscoveryPreview(null) }
          : verActive && versionPreview
            ? { active: true, title: versionPreview.label, summary: versionPreview.summary, approveLabel: "Approve Restore", busy: ws.busy, previewPages: verPages, activePreviewPageId: auxPageId || verPages[0]?.id, onSelectPreviewPage: setAuxPageId, onApprove: () => void versionPreview.onApprove().then(() => setVersionPreview(null)), onDiscard: () => setVersionPreview(null) }
            : undefined;

  const previewDocument = ai.isVisualPreview ? ai.proposal!.proposed_document! : autofixActive ? autofixState!.preview.proposed_document : mcpActive ? mcpInbox.mcpPreview!.proposed_document : discActive ? discoveryPreview!.proposed_document : verActive ? versionPreview!.document : ws.activeDoc;
  const previewLayout = ai.isVisualPreview ? ai.previewLayout : autofixActive ? autofixLayout : mcpActive ? mcpInbox.mcpPreviewLayout : discActive ? (discLayouts[0] ?? ws.layout ?? makeFallbackLayout(discoveryPreview!.proposed_document)) : verActive ? (versionPreview!.layouts.find((l) => l.page_id === auxPageId) ?? versionPreview!.layouts[0] ?? ws.layout ?? makeFallbackLayout(versionPreview!.document)) : ws.layout;
  const previewDiff = ai.isVisualPreview ? ai.previewDiff : autofixActive ? autofixState?.diff : mcpActive ? mcpInbox.mcpPreviewDiff : verActive ? versionPreview?.diff : undefined;

  return {
    previewDocument, previewLayout, previewDiff, activePreviewOverlay, isPreviewActive: Boolean(activePreviewOverlay?.active),
    handlePreviewAutofix, handlePreviewDiscovery, handlePreviewVersion, clearNonAiMcp, clearAllPreviews
  };
}

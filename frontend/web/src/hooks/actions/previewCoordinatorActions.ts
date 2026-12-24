import type {
  AiProposalDiff,
  ArchitectureDocument,
  FindingAutoFixPreview,
  LayoutResult
} from "../../api/types";
import type { LocalCanvasApiPort } from "../../api/client";
import type { PreviewDiffSets } from "../../canvas/layoutAdapter";
import type { CaptureConflictFn } from "../ai/useConflictRecovery";
import type { SelectedElement } from "../canvas/useCanvasMutations";

export interface DriftCanvasPreviewRequest {
  docId: string;
  revision: number;
  baseFp: string;
  proposalId: string;
  topologyPatch: unknown;
  approvalToken: unknown;
  summary?: string;
}

export interface VersionPreviewSlot {
  versionId: string;
  label: string;
  summary?: string;
  document: ArchitectureDocument;
  layouts: LayoutResult[];
  diff?: PreviewDiffSets;
  onApprove: () => Promise<void>;
}

export interface AuxPreviewState {
  document: ArchitectureDocument;
  layouts: LayoutResult[];
  diff?: PreviewDiffSets;
  title?: string;
  summary?: string;
  approveLabel?: string;
  onApprove?: () => void;
}

export interface PreviewActionContext {
  api: LocalCanvasApiPort;
  activeDocId: string;
  revision: number;
  topoFp: string;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  triggerFit: () => void;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  clearNonAiMcp: () => void;
  setActiveTab: (tab: import("../../api/types").WorkbenchTab) => void;
  openAux: (next: AuxPreviewState, pageId?: string) => void;
  captureConflict: CaptureConflictFn;
}

export function toDiffSets(d?: AiProposalDiff | null): PreviewDiffSets | undefined {
  if (!d) return undefined;
  const s = (a?: string[]) => new Set(a ?? []);
  return {
    addedNodes: s(d.added_nodes),
    updatedNodes: new Set([...(d.updated_nodes ?? []), ...(d.moved_nodes ?? [])]),
    deletedNodes: s(d.deleted_nodes),
    addedContainers: s(d.added_containers),
    updatedContainers: s(d.updated_containers),
    deletedContainers: s(d.deleted_containers),
    addedEdges: s(d.added_edges),
    updatedEdges: s(d.updated_edges),
    deletedEdges: s(d.deleted_edges)
  };
}

export async function execPreviewAutofix(ctx: PreviewActionContext, preview: FindingAutoFixPreview) {
  const { buildAutofixDiff, formatAutofixDelta } = await import("../../canvas/patches/autofixPreview");
  if (!preview.proposed_document) return;
  const targetPageId =
    preview.auto_fix.patch.target_page_id || preview.after_layout?.layouts?.[0]?.page_id || "";
  ctx.openAux(
    {
      document: preview.proposed_document,
      layouts: preview.after_layout?.layouts ?? [],
      diff: buildAutofixDiff(preview),
      summary: `${formatAutofixDelta(preview.guardrail_preview?.cost_delta?.delta_monthly_usd ?? 0)} · ${preview.auto_fix.summary}`,
      onApprove: () =>
        void import("./documentMutationActions").then(({ execApproveAutofix }) =>
          execApproveAutofix({
            api: ctx.api,
            preview,
            activeDocId: ctx.activeDocId,
            revision: ctx.revision,
            topoFp: ctx.topoFp,
            clearAutofix: ctx.clearNonAiMcp,
            refreshAll: ctx.refreshAll,
            setBusy: ctx.setBusy,
            showInfo: ctx.showInfo,
            showError: ctx.showError,
            captureConflict: ctx.captureConflict
          })
        )
    },
    targetPageId
  );
}

export async function execPreviewDriftToDiagram(
  ctx: PreviewActionContext,
  req: DriftCanvasPreviewRequest
) {
  ctx.setBusy(true);
  try {
    const res = await ctx.api.previewDriftToDiagram(req.docId, req.topologyPatch);
    ctx.openAux(
      {
        document: res.proposed_document,
        layouts: res.page_layouts,
        diff: toDiffSets(res.diff),
        title: "Drift Sync Preview (IaC -> Diagram)",
        summary: req.summary ?? res.diff?.patch_summary ?? "IaC -> Diagram proposal",
        approveLabel: "Approve & Apply Sync",
        onApprove: () => {
          ctx.setBusy(true);
          void ctx.api
            .applyDriftSync(req.docId, {
              direction: "iac_to_diagram",
              proposal_id: req.proposalId,
              expected_document_revision: req.revision,
              base_topology_fingerprint: req.baseFp,
              approval_token: req.approvalToken,
              request_id: `web-sync-${Date.now()}`
            })
            .then(async () => {
              ctx.clearNonAiMcp();
              await ctx.refreshAll(req.docId);
              ctx.showInfo("Synced IaC -> Diagram.");
            })
            .catch((err) => {
              if (
                !ctx.captureConflict(err, {
                  source: "canvas_mutation",
                  docId: req.docId,
                  expectedRevision: req.revision
                })
              ) {
                ctx.showError(err);
              }
            })
            .finally(() => ctx.setBusy(false));
        }
      },
      res.page_layouts[0]?.page_id ?? res.proposed_document.pages[0]?.id ?? ""
    );
  } catch (err) {
    ctx.showError(err);
  } finally {
    ctx.setBusy(false);
  }
}

export type { SelectedElement };

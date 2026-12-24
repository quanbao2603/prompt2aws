import React from "react";

import { ALLOWED_DRIFT_IAC_EXTS } from "../../../api/limits";
import type { ArchitectureDocument } from "../../../api/types";
import type { DriftCanvasPreviewRequest } from "../../../hooks/canvas/usePreviewCoordinator";
import { DismissibleBanner } from "../../shell/DismissibleBanner";
import { EmptyWorkbenchNotice, WorkbenchError } from "../../workbench/WorkbenchShared";
import { DriftProposalPanel } from "./DriftProposalPanel";
import { DriftQuickGuide } from "./DriftQuickGuide";
import { DriftReportPanel } from "./DriftReportPanel";
import { DriftSourcePanel } from "./DriftSourcePanel";
import { DriftResultTabs, DriftTopbar, computeTopbarCtaState } from "./DriftTopbar";
import { useDriftController, type DriftViewApi } from "./driftController";
import { SAMPLE_CFN, SAMPLE_TF } from "./driftHelpers";

export type { DriftViewApi };

export interface DriftViewProps {
  api: DriftViewApi;
  docId: string;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  topologyFingerprint?: string;
  onSelectPage?: (pageId: string) => void;
  onDocMutated?: () => Promise<void> | void;
  onPreviewOnCanvas?: (req: DriftCanvasPreviewRequest) => Promise<void> | void;
  onHighlightNodes?: (ids: string[]) => void;
  onJumpToCanvas?: () => void;
}

export const DriftWorkbenchView: React.FC<DriftViewProps> = ({
  api,
  docId,
  activePageId,
  document,
  topologyFingerprint,
  onSelectPage,
  onDocMutated,
  onPreviewOnCanvas,
  onHighlightNodes,
  onJumpToCanvas
}) => {
  const drift = useDriftController({
    api,
    docId,
    activePageId,
    document,
    topologyFingerprint,
    onSelectPage,
    onDocMutated
  });

  if (!docId) {
    return <EmptyWorkbenchNotice title="Drift Detection & Controlled Bi-Directional Sync" />;
  }

  const result = drift.compareResp?.comparison ?? null;
  const comparedSourceLabel = drift.compareResp
    ? drift.compareResp.source_rel_path ?? drift.compareResp.source_id ?? drift.compareResp.source_kind
    : undefined;
  const currentProposalId =
    drift.compareResp?.proposal_id ?? drift.compareResp?.comparison.source_to_diagram_proposal.proposal_id;
  const isApplied = Boolean(drift.appliedProposalId && currentProposalId === drift.appliedProposalId);
  const revisionDrifted = Boolean(
    result && document && drift.compareResp && result.drift.diagram_revision !== document.document_revision
  );
  const cta = computeTopbarCtaState(drift.leftTab, drift.loading, Boolean(drift.content.trim()), drift.selectedPath);

  return (
    <div className="flex h-full flex-col p2a-bg-s p2a-txt">
      <input
        ref={drift.fileInputRef}
        type="file"
        accept={ALLOWED_DRIFT_IAC_EXTS.join(",")}
        data-testid="drift-file-upload"
        className="hidden"
        onChange={(e) => {
          drift.handleFileUpload(e.target.files?.[0]);
          e.target.value = "";
        }}
      />
      <DriftTopbar
        policy={drift.policy}
        onPolicyChange={drift.setPolicy}
        pages={drift.pages}
        selectedPageId={drift.selectedPageId}
        onPageScopeChange={drift.handlePageScopeChange}
        primaryDisabled={cta.disabled}
        primaryLabel={cta.label}
        primaryTestId={cta.testId}
        onPrimaryCompare={drift.handleRunPrimaryCompare}
      />

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 overflow-hidden p-4 lg:grid-cols-2">
        <DriftSourcePanel
          leftTab={drift.leftTab}
          onTabChange={drift.setLeftTab}
          sourceKind={drift.sourceKind}
          content={drift.content}
          originLabel={drift.sourceOrigin}
          loading={drift.loading}
          pendingTemplateKind={drift.pendingTemplateKind}
          workspaceFiles={drift.workspaceFiles}
          selectedPath={drift.selectedPath}
          workspaceContent={drift.workspaceContent}
          workspaceLoading={drift.workspaceLoading}
          cloudForm={drift.cloudForm}
          onCloudFormChange={drift.setCloudForm}
          loadDiscoveryTargets={api.getDiscoveryTargets}
          onFormatChange={drift.handleSourceKindChange}
          onUploadClick={() => drift.fileInputRef.current?.click()}
          onContentChange={(next) => {
            drift.setContent(next);
            drift.setSourceOrigin("Edited locally");
            drift.setPendingTemplateKind(null);
          }}
          onLoadSample={() => {
            drift.setContent(drift.sourceKind === "cloudformation" ? SAMPLE_CFN : SAMPLE_TF);
            drift.setSourceOrigin("Sample template");
            drift.setPendingTemplateKind(null);
          }}
          onReplaceWithSample={() => {
            const target = drift.pendingTemplateKind ?? drift.sourceKind;
            drift.setContent(target === "cloudformation" ? SAMPLE_CFN : SAMPLE_TF);
            drift.setSourceOrigin("Sample template");
            drift.setPendingTemplateKind(null);
          }}
          onKeepCurrent={() => drift.setPendingTemplateKind(null)}
          onSelectWorkspacePath={drift.setSelectedPath}
          onEditWorkspaceCopy={
            drift.workspaceContent
              ? () => {
                  drift.setContent(drift.workspaceContent);
                  drift.setSourceKind(drift.workspaceKind);
                  drift.setSourceOrigin(`Copy of ${drift.selectedPath}`);
                  drift.setPendingTemplateKind(null);
                  drift.setLeftTab("paste");
                }
              : undefined
          }
        />

        <div className="p2a-card flex min-h-0 flex-col overflow-hidden rounded border">
          <DriftResultTabs
            previewMode={drift.previewMode}
            onSelectMode={drift.setPreviewMode}
            hasResult={Boolean(result)}
          />

          {drift.error ? <WorkbenchError message={drift.error} onDismiss={() => drift.setError(null)} /> : null}
          {drift.notice ? (
            <DismissibleBanner tone="success" className="m-3" onDismiss={() => drift.setNotice(null)}>
              {drift.notice}
            </DismissibleBanner>
          ) : null}
          {revisionDrifted ? (
            <DismissibleBanner tone="warning" className="mx-3 mt-3" onDismiss={() => drift.setCompareResp(null)}>
              Diagram revision changed after comparison. Re-run compare for an up-to-date proposal.{" "}
              <button type="button" onClick={drift.rerunLastCompare} className="underline font-semibold">
                Re-compare now
              </button>
            </DismissibleBanner>
          ) : null}

          <div className="flex-1 overflow-y-auto p-3 text-xs">
            {!result || !drift.compareResp ? (
              <DriftQuickGuide
                loading={drift.loading}
                onRunSampleTerraform={() => drift.runContentCompare(SAMPLE_TF, "terraform")}
                onRunMockCloud={() => drift.runCloudCompare({ target: "mock", region: "us-east-1", policy: drift.policy })}
              />
            ) : drift.previewMode === "drift" ? (
              <DriftReportPanel
                report={result.drift}
                document={document}
                scopedPageId={drift.effectivePageId}
                comparedSource={comparedSourceLabel}
                linkingBusy={drift.linkingBusy}
                onHighlight={(id, pageId) => {
                  if (pageId) onSelectPage?.(pageId);
                  onHighlightNodes?.([id]);
                  onJumpToCanvas?.();
                }}
                onLinkMatches={drift.handleLinkMatches}
              />
            ) : (
              <DriftProposalPanel
                mode={drift.previewMode}
                compareResp={drift.compareResp}
                document={document}
                selectedPath={drift.selectedPath}
                loading={drift.loading}
                applied={isApplied}
                onPreviewCanvas={
                  onPreviewOnCanvas
                    ? () =>
                        void onPreviewOnCanvas({
                          docId,
                          revision: document?.document_revision ?? 0,
                          baseFp: drift.compareResp?.base_topology_fingerprint ?? topologyFingerprint ?? result.drift.diagram_topology_fingerprint ?? "",
                          proposalId: drift.compareResp?.proposal_id ?? result.source_to_diagram_proposal.proposal_id,
                          topologyPatch: result.source_to_diagram_proposal.topology_patch,
                          approvalToken: drift.compareResp?.approval_token,
                          summary: result.source_to_diagram_proposal.topology_patch.summary
                        })
                    : undefined
                }
                onApplySync={drift.handleApplySync}
              />
            )}
          </div>
        </div>
      </div>
    </div>
  );
};

export default DriftWorkbenchView;

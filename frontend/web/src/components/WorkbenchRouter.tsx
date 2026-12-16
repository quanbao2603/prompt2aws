import React, { Suspense, useRef, useState } from "react";

import type {
  ArchitectureDocument,
  ArchitectureReviewBundle,
  DiscoveryPreviewResponse,
  FindingAutoFixPreview,
  HclValidationReport,
  PricingReport,
  SimulationRun,
  TerraformBundle,
  WorkbenchTab
} from "../api/types";
import type { DriftCanvasPreviewRequest } from "../hooks/usePreviewCoordinator";
import {
  getWorkbenchTabEntry,
  type WorkbenchRouterApi
} from "./workbench/tabRegistry";

interface WorkbenchRouterProps {
  api: WorkbenchRouterApi;
  activeTab: Exclude<WorkbenchTab, "canvas">;
  activeDocId: string;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  topologyFingerprint?: string;
  bottleneckNodeIds: ReadonlySet<string>;
  onHighlightNodes: (ids: string[]) => void;
  onJumpToCanvas: () => void;
  onSelectPage?: (pageId: string) => void;
  onDocMutated?: () => Promise<void> | void;
  onApproveDiscoveredDoc: (doc: ArchitectureDocument) => Promise<boolean | void>;
  onPreviewDiscovery?: (preview: DiscoveryPreviewResponse) => void;
  onPreviewAutofix?: (preview: FindingAutoFixPreview) => void;
  onPreviewDriftToDiagram?: (req: DriftCanvasPreviewRequest) => Promise<void> | void;
  onSendFindingToAi?: (prompt: string, affectedIds: string[]) => void;
}

export const WorkbenchRouter: React.FC<WorkbenchRouterProps> = ({
  api,
  activeTab,
  activeDocId,
  activePageId,
  document,
  topologyFingerprint,
  bottleneckNodeIds,
  onHighlightNodes,
  onJumpToCanvas,
  onSelectPage,
  onDocMutated,
  onApproveDiscoveredDoc,
  onPreviewDiscovery,
  onPreviewAutofix,
  onPreviewDriftToDiagram,
  onSendFindingToAi
}) => {
  const docRev = document?.document_revision ?? 0;
  const reviewCache = useRef<{
    key: string;
    bundle: ArchitectureReviewBundle;
    hclReport: HclValidationReport | null;
  } | null>(null);
  const tfCache = useRef<{ key: string; bundle: TerraformBundle } | null>(null);
  const priceCache = useRef<{ key: string; report: PricingReport } | null>(null);
  const [simCache, setSimCache] = useState<{ key: string; run: SimulationRun } | null>(null);

  const entry = getWorkbenchTabEntry(activeTab);

  return (
    <Suspense
      fallback={
        <div className="flex h-full items-center justify-center text-xs p2a-muted">
          Loading workbench panel...
        </div>
      }
    >
      {entry?.renderView
        ? entry.renderView({
            api,
            activeDocId,
            activePageId,
            document,
            docRevision: docRev,
            topologyFingerprint,
            bottleneckNodeIds,
            reviewCache,
            tfCache,
            priceCache,
            simCache,
            setSimCache,
            onHighlightNodes,
            onJumpToCanvas,
            onSelectPage,
            onDocMutated,
            onApproveDiscoveredDoc,
            onPreviewDiscovery,
            onPreviewAutofix,
            onPreviewDriftToDiagram,
            onSendFindingToAi
          })
        : null}
    </Suspense>
  );
};

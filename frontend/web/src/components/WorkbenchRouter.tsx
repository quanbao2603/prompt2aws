import React, { Suspense, lazy, useRef, useState } from "react";

import type { DocumentApiPort, GovernanceApiPort, WorkbenchApiPort } from "../api/client";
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

const TerraformView = lazy(() => import("./workbench/TerraformView"));
const PricingView = lazy(() => import("./workbench/PricingView"));
const SimulationView = lazy(() => import("./workbench/SimulationView"));
const DiscoveryView = lazy(() => import("./workbench/DiscoveryView"));
const FindingsView = lazy(() => import("./governance/FindingsView"));
const DriftView = lazy(() => import("./governance/DriftView"));

interface WorkbenchRouterProps {
  api: WorkbenchApiPort & GovernanceApiPort & Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;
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
  const reviewCache = useRef<{ key: string; bundle: ArchitectureReviewBundle; hclReport: HclValidationReport | null } | null>(null);
  const tfCache = useRef<{ key: string; bundle: TerraformBundle } | null>(null);
  const priceCache = useRef<{ key: string; report: PricingReport } | null>(null);
  const [simCache, setSimCache] = useState<{ key: string; run: SimulationRun } | null>(null);

  return (
    <Suspense
      fallback={
        <div className="flex h-full items-center justify-center text-xs p2a-muted">
          Loading workbench panel...
        </div>
      }
    >
      {activeTab === "findings" ? (
        <FindingsView
          api={api}
          docId={activeDocId}
          docRevision={docRev}
          cachedReview={reviewCache.current}
          onCacheReview={(entry) => { reviewCache.current = entry; }}
          onHighlightAffected={onHighlightNodes}
          onJumpToCanvas={onJumpToCanvas}
          onPreviewAutofix={onPreviewAutofix}
          onSendFindingToAi={onSendFindingToAi}
        />
      ) : activeTab === "drift" ? (
        <DriftView
          api={api}
          docId={activeDocId}
          document={document}
          topologyFingerprint={topologyFingerprint}
          onDocMutated={onDocMutated}
          onPreviewOnCanvas={onPreviewDriftToDiagram}
        />
      ) : activeTab === "terraform" ? (
        <TerraformView
          api={api}
          docId={activeDocId}
          docRevision={docRev}
          cachedBundle={tfCache.current}
          onCacheBundle={(entry) => { tfCache.current = entry; }}
        />
      ) : activeTab === "pricing" ? (
        <PricingView
          api={api}
          docId={activeDocId}
          activePageId={activePageId}
          document={document}
          cachedPricing={priceCache.current}
          onCachePricing={(entry) => { priceCache.current = entry; }}
          onSelectPage={onSelectPage}
          onDocMutated={onDocMutated}
        />
      ) : activeTab === "simulation" ? (
        <SimulationView
          api={api}
          docId={activeDocId}
          docRevision={docRev}
          cachedRun={simCache}
          onCacheRun={setSimCache}
          highlightedBottlenecks={bottleneckNodeIds}
          onHighlightBottlenecks={onHighlightNodes}
          onJumpToCanvas={onJumpToCanvas}
        />
      ) : (
        <DiscoveryView
          api={api}
          activeDocId={activeDocId}
          onApproveDiscoveredDoc={onApproveDiscoveredDoc}
          onPreviewOnCanvas={onPreviewDiscovery}
        />
      )}
    </Suspense>
  );
};

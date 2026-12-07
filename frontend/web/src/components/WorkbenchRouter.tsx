import React, { Suspense, lazy } from "react";

import type { DocumentApiPort, GovernanceApiPort, WorkbenchApiPort } from "../api/client";
import type {
  ArchitectureDocument,
  DiscoveryPreviewResponse,
  FindingAutoFixPreview,
  WorkbenchTab
} from "../api/types";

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
  onSendFindingToAi
}) => (
  <Suspense
    fallback={
      <div className="flex h-full items-center justify-center text-xs text-[var(--p2a-text-muted)]">
        Loading workbench panel...
      </div>
    }
  >
    {activeTab === "findings" ? (
      <FindingsView
        api={api}
        docId={activeDocId}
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
      />
    ) : activeTab === "terraform" ? (
      <TerraformView api={api} docId={activeDocId} />
    ) : activeTab === "pricing" ? (
      <PricingView
        api={api}
        docId={activeDocId}
        activePageId={activePageId}
        document={document}
        onSelectPage={onSelectPage}
        onDocMutated={onDocMutated}
      />
    ) : activeTab === "simulation" ? (
      <SimulationView
        api={api}
        docId={activeDocId}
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

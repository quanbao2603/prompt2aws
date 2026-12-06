import React, { Suspense, lazy } from "react";

import type { GovernanceApiPort, WorkbenchApiPort } from "../api/client";
import type { ArchitectureDocument, FindingAutoFixPreview, WorkbenchTab } from "../api/types";

const TerraformView = lazy(() => import("./workbench/TerraformView"));
const PricingView = lazy(() => import("./workbench/PricingView"));
const SimulationView = lazy(() => import("./workbench/SimulationView"));
const DiscoveryView = lazy(() => import("./workbench/DiscoveryView"));
const FindingsView = lazy(() => import("./governance/FindingsView"));
const DriftView = lazy(() => import("./governance/DriftView"));

interface WorkbenchRouterProps {
  api: WorkbenchApiPort & GovernanceApiPort;
  activeTab: Exclude<WorkbenchTab, "canvas">;
  activeDocId: string;
  activePageId?: string;
  bottleneckNodeIds: ReadonlySet<string>;
  onHighlightNodes: (ids: string[]) => void;
  onJumpToCanvas: () => void;
  onApproveDiscoveredDoc: (doc: ArchitectureDocument) => Promise<void>;
  onPreviewAutofix?: (preview: FindingAutoFixPreview) => void;
}

export const WorkbenchRouter: React.FC<WorkbenchRouterProps> = ({
  api,
  activeTab,
  activeDocId,
  activePageId,
  bottleneckNodeIds,
  onHighlightNodes,
  onJumpToCanvas,
  onApproveDiscoveredDoc,
  onPreviewAutofix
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
      />
    ) : activeTab === "drift" ? (
      <DriftView api={api} docId={activeDocId} />
    ) : activeTab === "terraform" ? (
      <TerraformView api={api} docId={activeDocId} />
    ) : activeTab === "pricing" ? (
      <PricingView api={api} docId={activeDocId} activePageId={activePageId} />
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
      />
    )}
  </Suspense>
);

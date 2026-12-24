import React, { lazy } from "react";

import type { DocumentApiPort, GovernanceApiPort, WorkbenchApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  ArchitectureReviewBundle,
  DiscoveryPreviewResponse,
  DocumentSummary,
  FindingAutoFixPreview,
  HclValidationReport,
  LiveGovernanceReviewBundle,
  PricingReport,
  SessionModelProfile,
  SimulationRun,
  TerraformBundle
} from "../../api/types";
import type { DriftCanvasPreviewRequest } from "../../hooks/canvas/usePreviewCoordinator";
import {
  IcoCode,
  IcoCompare,
  IcoLayers,
  IcoPulse,
  IcoSearch,
  IcoShield
} from "../SvgIcon";

const IcoDollar: React.FC<{ className?: string }> = ({ className }) => (
  <span aria-hidden="true" className={`${className ?? ""} inline-flex items-center justify-center font-bold leading-none`}>$</span>
);

const FindingsView = lazy(() => import("../governance/FindingsView"));
const DriftView = lazy(() => import("../governance/drift/DriftView"));
const TerraformView = lazy(() => import("./terraform/TerraformView"));
const PricingView = lazy(() => import("./pricing/PricingView"));
const SimulationView = lazy(() => import("./simulation/SimulationView"));
const DiscoveryView = lazy(() => import("./discovery/DiscoveryView"));

export type WorkbenchRouterApi = WorkbenchApiPort &
  GovernanceApiPort &
  Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;

export interface WorkbenchViewRenderContext {
  api: WorkbenchRouterApi;
  activeDocId: string;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  docRevision: number;
  topologyFingerprint?: string;
  bottleneckNodeIds: ReadonlySet<string>;
  reviewCache: React.MutableRefObject<{
    key: string;
    bundle: ArchitectureReviewBundle;
    hclReport: HclValidationReport | null;
    liveResult?: LiveGovernanceReviewBundle | null;
  } | null>;
  tfCache: React.MutableRefObject<{ key: string; bundle: TerraformBundle } | null>;
  priceCache: React.MutableRefObject<{ key: string; report: PricingReport } | null>;
  simCache: { key: string; run: SimulationRun } | null;
  setSimCache: React.Dispatch<React.SetStateAction<{ key: string; run: SimulationRun } | null>>;
  onHighlightNodes: (ids: string[]) => void;
  onJumpToCanvas: () => void;
  onSelectPage?: (pageId: string) => void;
  onDocMutated?: () => Promise<void> | void;
  onApproveDiscoveredDoc: (doc: ArchitectureDocument) => Promise<boolean | void>;
  onPreviewDiscovery?: (preview: DiscoveryPreviewResponse) => void;
  onPreviewAutofix?: (preview: FindingAutoFixPreview) => void;
  onPreviewDriftToDiagram?: (req: DriftCanvasPreviewRequest) => Promise<void> | void;
  onSendFindingToAi?: (prompt: string, affectedIds: string[]) => void;
  sessionModels?: SessionModelProfile[];
  selectedModelKey?: string;
  onSelectModelKey?: (key: string) => void;
  onOpenApiKeys?: () => void;
  documents?: DocumentSummary[];
  onOpenAwsImport?: () => void;
}

export interface WorkbenchTabDescriptor {
  readonly id: string;
  readonly label: string;
  readonly description: string;
  readonly shortcutLabel: string;
  readonly paletteTitle: string;
  readonly inToolsDropdown: boolean;
  readonly icon: React.FC<{ className?: string }>;
  readonly renderView: ((ctx: WorkbenchViewRenderContext) => React.ReactNode) | null;
}

export const WORKBENCH_TAB_REGISTRY = [
  {
    id: "canvas",
    label: "Canvas",
    description: "Interactive architecture diagram",
    shortcutLabel: "> Switch Tab: Canvas",
    paletteTitle: "Switch Tab: Canvas",
    inToolsDropdown: false,
    icon: IcoLayers,
    renderView: null
  },
  {
    id: "findings",
    label: "Findings",
    description: "Well-Architected & guardrails",
    shortcutLabel: "> Switch Tab: Findings",
    paletteTitle: "Switch Tab: Findings",
    inToolsDropdown: true,
    icon: IcoShield,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <FindingsView
        api={ctx.api}
        docId={ctx.activeDocId}
        docRevision={ctx.docRevision}
        activePageId={ctx.activePageId}
        document={ctx.document}
        onSelectPage={ctx.onSelectPage}
        cachedReview={ctx.reviewCache.current}
        onCacheReview={(entry) => {
          ctx.reviewCache.current = entry;
        }}
        onHighlightAffected={ctx.onHighlightNodes}
        onJumpToCanvas={ctx.onJumpToCanvas}
        onPreviewAutofix={ctx.onPreviewAutofix}
        onSendFindingToAi={ctx.onSendFindingToAi}
      />
    )
  },
  {
    id: "drift",
    label: "Drift",
    description: "IaC & Cloud drift sync",
    shortcutLabel: "> Switch Tab: Drift",
    paletteTitle: "Switch Tab: Drift",
    inToolsDropdown: true,
    icon: IcoCompare,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <DriftView
        api={ctx.api}
        docId={ctx.activeDocId}
        activePageId={ctx.activePageId}
        document={ctx.document}
        topologyFingerprint={ctx.topologyFingerprint}
        onSelectPage={ctx.onSelectPage}
        onDocMutated={ctx.onDocMutated}
        onPreviewOnCanvas={ctx.onPreviewDriftToDiagram}
        onHighlightNodes={ctx.onHighlightNodes}
        onJumpToCanvas={ctx.onJumpToCanvas}
      />
    )
  },
  {
    id: "terraform",
    label: "Terraform",
    description: "HCL, CFN, CDK & AI Enhance",
    shortcutLabel: "> Switch Tab: Terraform",
    paletteTitle: "Switch Tab: Terraform",
    inToolsDropdown: true,
    icon: IcoCode,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <TerraformView
        api={ctx.api}
        docId={ctx.activeDocId}
        docRevision={ctx.docRevision}
        activePageId={ctx.activePageId}
        document={ctx.document}
        cachedBundle={ctx.tfCache.current}
        onCacheBundle={(entry) => {
          ctx.tfCache.current = entry;
        }}
        onHighlightNodes={ctx.onHighlightNodes}
        onJumpToCanvas={ctx.onJumpToCanvas}
        sessionModels={ctx.sessionModels}
        selectedModelKey={ctx.selectedModelKey}
        onSelectModelKey={ctx.onSelectModelKey}
        onOpenApiKeys={ctx.onOpenApiKeys}
      />
    )
  },
  {
    id: "pricing",
    label: "Pricing",
    description: "Monthly AWS cost estimate",
    shortcutLabel: "> Switch Tab: Pricing",
    paletteTitle: "Switch Tab: Pricing",
    inToolsDropdown: true,
    icon: IcoDollar,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <PricingView
        api={ctx.api}
        docId={ctx.activeDocId}
        activePageId={ctx.activePageId}
        document={ctx.document}
        cachedPricing={ctx.priceCache.current}
        onCachePricing={(entry) => {
          ctx.priceCache.current = entry;
        }}
        onSelectPage={ctx.onSelectPage}
        onDocMutated={ctx.onDocMutated}
        onPricingSynced={() => {
          ctx.reviewCache.current = null;
        }}
      />
    )
  },
  {
    id: "simulation",
    label: "Simulation",
    description: "Traffic & bottleneck flow",
    shortcutLabel: "> Switch Tab: Simulation",
    paletteTitle: "Switch Tab: Simulation",
    inToolsDropdown: true,
    icon: IcoPulse,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <SimulationView
        api={ctx.api}
        docId={ctx.activeDocId}
        docRevision={ctx.docRevision}
        document={ctx.document}
        activePageId={ctx.activePageId}
        cachedRun={ctx.simCache}
        onCacheRun={ctx.setSimCache}
        highlightedBottlenecks={ctx.bottleneckNodeIds}
        onHighlightBottlenecks={ctx.onHighlightNodes}
        onJumpToCanvas={ctx.onJumpToCanvas}
      />
    )
  },
  {
    id: "discovery",
    label: "Discovery",
    description: "AWS / MiniStack preview",
    shortcutLabel: "> Switch Tab: Discovery",
    paletteTitle: "Switch Tab: Discovery",
    inToolsDropdown: true,
    icon: IcoSearch,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <DiscoveryView
        api={ctx.api}
        activeDocId={ctx.activeDocId}
        activePageId={ctx.activePageId}
        document={ctx.document}
        documents={ctx.documents}
        onOpenAwsImport={ctx.onOpenAwsImport}
        onApproveDiscoveredDoc={ctx.onApproveDiscoveredDoc}
        onPreviewOnCanvas={ctx.onPreviewDiscovery}
      />
    )
  }
] as const satisfies readonly WorkbenchTabDescriptor[];

export type WorkbenchTab = (typeof WORKBENCH_TAB_REGISTRY)[number]["id"];
export type WorkbenchToolTab = Exclude<WorkbenchTab, "canvas">;

export function getWorkbenchTabEntry(tab: WorkbenchTab) {
  return WORKBENCH_TAB_REGISTRY.find((entry) => entry.id === tab);
}

export function getWorkbenchToolTabs() {
  return WORKBENCH_TAB_REGISTRY.filter(
    (entry): entry is Extract<(typeof WORKBENCH_TAB_REGISTRY)[number], { inToolsDropdown: true }> =>
      entry.inToolsDropdown
  );
}

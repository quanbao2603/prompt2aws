import React, { lazy } from "react";

import type { DocumentApiPort, GovernanceApiPort, WorkbenchApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  ArchitectureReviewBundle,
  DiscoveryPreviewResponse,
  FindingAutoFixPreview,
  HclValidationReport,
  PricingReport,
  SimulationRun,
  TerraformBundle
} from "../../api/types";
import type { DriftCanvasPreviewRequest } from "../../hooks/usePreviewCoordinator";
import { IcoCode, IcoCompare, IcoLayers, IcoPulse, IcoSearch, IcoShield } from "../SvgIcon";

const IcoDollar: React.FC<{ className?: string }> = ({ className }) => (
  <span aria-hidden="true" className={`${className ?? ""} inline-flex items-center justify-center font-bold leading-none`}>$</span>
);

const FindingsView = lazy(() => import("../governance/FindingsView"));
const DriftView = lazy(() => import("../governance/DriftView"));
const TerraformView = lazy(() => import("./TerraformView"));
const PricingView = lazy(() => import("./PricingView"));
const SimulationView = lazy(() => import("./SimulationView"));
const DiscoveryView = lazy(() => import("./DiscoveryView"));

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
}

export interface WorkbenchTabDescriptor {
  readonly id: string;
  readonly label: string;
  readonly description: string;
  readonly shortcutLabel: string;
  readonly paletteTitle: string;
  readonly inToolsDropdown: boolean;
  readonly icon: React.FC<{ className?: string }>;
  readonly lazyComponent: React.LazyExoticComponent<React.ComponentType<any>> | null;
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
    lazyComponent: null,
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
    lazyComponent: FindingsView,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <FindingsView
        api={ctx.api}
        docId={ctx.activeDocId}
        docRevision={ctx.docRevision}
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
    description: "Compare IaC drift",
    shortcutLabel: "> Switch Tab: Drift",
    paletteTitle: "Switch Tab: Drift",
    inToolsDropdown: true,
    icon: IcoCompare,
    lazyComponent: DriftView,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <DriftView
        api={ctx.api}
        docId={ctx.activeDocId}
        document={ctx.document}
        topologyFingerprint={ctx.topologyFingerprint}
        onDocMutated={ctx.onDocMutated}
        onPreviewOnCanvas={ctx.onPreviewDriftToDiagram}
      />
    )
  },
  {
    id: "terraform",
    label: "Terraform",
    description: "Offline HCL baseline",
    shortcutLabel: "> Switch Tab: Terraform",
    paletteTitle: "Switch Tab: Terraform",
    inToolsDropdown: true,
    icon: IcoCode,
    lazyComponent: TerraformView,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <TerraformView
        api={ctx.api}
        docId={ctx.activeDocId}
        docRevision={ctx.docRevision}
        cachedBundle={ctx.tfCache.current}
        onCacheBundle={(entry) => {
          ctx.tfCache.current = entry;
        }}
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
    lazyComponent: PricingView,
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
    lazyComponent: SimulationView,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <SimulationView
        api={ctx.api}
        docId={ctx.activeDocId}
        docRevision={ctx.docRevision}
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
    lazyComponent: DiscoveryView,
    renderView: (ctx: WorkbenchViewRenderContext) => (
      <DiscoveryView
        api={ctx.api}
        activeDocId={ctx.activeDocId}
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

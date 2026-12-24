import type React from "react";

import {
  IcoAutoLayout,
  IcoCloud,
  IcoCloudImport,
  IcoCode,
  IcoDownload,
  IcoNote,
  IcoPanel,
  IcoPlay,
  IcoServer,
  IcoShield,
  IcoSliders,
  IcoSparkles,
  IcoUndo,
  IcoUsers
} from "../SvgIcon";

export type TourPlacement = "right" | "bottom" | "left" | "top" | "center";

export type TourRevealTarget =
  | "dock-panels"
  | "dock-panels-annotations"
  | "dock-tools"
  | "header-projects"
  | "header-tools"
  | "header-export"
  | null;

export type TourIconComponent = React.FC<{
  className?: string;
  style?: React.CSSProperties;
}>;

export interface TourStep {
  id: string;
  title: string;
  description: string;
  targetSelector: string;
  fallbackSelector?: string;
  reveal?: TourRevealTarget;
  highlights?: readonly string[];
  placement: TourPlacement;
  icon: TourIconComponent;
  iconCls: string;
}

const tid = (id: string) => `[data-testid="${id}"]`;

export const TOUR_STEPS: readonly TourStep[] = [
  {
    id: "panels-ai",
    title: "Panels: AI Architect & Ask AI",
    description: "Two AI assistants in Panels (OpenAI, Gemini, Bedrock, Ollama & BYOK).",
    targetSelector: tid("dock-ai-group"),
    fallbackSelector: tid("dock-panel"),
    reveal: "dock-panels",
    highlights: ["AI Architect: build/patch diagrams on the left.", "Ask AI: read-only Q&A on the right."],
    placement: "right",
    icon: IcoSparkles,
    iconCls: "p2a-aws"
  },
  {
    id: "panels-browse",
    title: "Panels: Catalog & Outline",
    description: "Official AWS icons and multi-page outline navigation.",
    targetSelector: tid("panel-menu-browse"),
    fallbackSelector: tid("dock-panel"),
    reveal: "dock-panels",
    highlights: ["AWS Catalog: drag AWS services & VPC/Subnet.", "Outline: search & jump to any element."],
    placement: "right",
    icon: IcoPanel,
    iconCls: "p2a-tok"
  },
  {
    id: "panels-annotations",
    title: "Panels: Add Annotation",
    description: "Document decisions in Panels without changing AWS IaC.",
    targetSelector: tid("panel-menu-annotations"),
    fallbackSelector: tid("dock-panel"),
    reveal: "dock-panels-annotations",
    highlights: ["Sticky Note: freeform notes.", "Callout: design decisions.", "Legend Box: color key (SVG/PNG/Draw.io)."],
    placement: "right",
    icon: IcoNote,
    iconCls: "p2a-twarn"
  },
  {
    id: "panels-aws-import",
    title: "Panels: Import from AWS",
    description: "Discover live cloud resources into a canvas preview.",
    targetSelector: tid("dock-aws-import"),
    fallbackSelector: tid("dock-panel"),
    reveal: "dock-panels",
    highlights: ["MiniStack (Local): scan localhost:4566.", "AWS Account: AWS SSO or RAM-only keys."],
    placement: "right",
    icon: IcoCloudImport,
    iconCls: "p2a-aws"
  },
  {
    id: "panels-mermaid-ministack",
    title: "Panels: Mermaid & MiniStack Sandbox",
    description: "Import Mermaid diagrams and test architectures in the local MiniStack loopback sandbox.",
    targetSelector: tid("dock-ministack-sandbox"),
    fallbackSelector: tid("dock-panel"),
    reveal: "dock-panels",
    highlights: [
      "Import Mermaid (.mmd): paste or upload flowchart/sequence diagrams.",
      "MiniStack Sandbox: deploy/teardown to 127.0.0.1:4566, 8 Mini-Consoles & Hybrid Simulation."
    ],
    placement: "right",
    icon: IcoServer,
    iconCls: "p2a-tok"
  },
  {
    id: "edit-controls",
    title: "Edit & Laser Pointer",
    description: "Editing and presentation tools; dragging pins coordinates.",
    targetSelector: tid("dock-edit-group"),
    highlights: ["Undo/Redo (Ctrl+Z/Y): Rust history.", "Laser Pointer (L/Esc): live trail.", "Delete (Del): remove selection."],
    placement: "right",
    icon: IcoUndo,
    iconCls: "p2a-tinf"
  },
  {
    id: "view-controls",
    title: "MiniMap & Traffic Playback",
    description: "Toggle MiniMap or simulate live traffic packets with Chaos Kill fault injection.",
    targetSelector: tid("dock-view-group"),
    highlights: [
      "MiniMap: overview & jump across large architectures.",
      "Traffic Playback: live latency packets, speed 0.5x/2x & Chaos Kill fault injection."
    ],
    placement: "right",
    icon: IcoPlay,
    iconCls: "p2a-tok"
  },
  {
    id: "collab-p2p",
    title: "Realtime Collaboration (P2P)",
    description: "Peer-to-peer WebRTC canvas collaboration with E2EE and zero relay server.",
    targetSelector: tid("dock-collab"),
    highlights: [
      "WebRTC P2P + E2EE: exchange invite/reply codes directly over loopback.",
      "Live sync: share edits, sync canvas & live remote cursors."
    ],
    placement: "right",
    icon: IcoUsers,
    iconCls: "p2a-tind"
  },
  {
    id: "setting-layout",
    title: "Setting: Layout & View",
    description: "Deterministic Rust compound layout and orthogonal routing.",
    targetSelector: tid("tools-menu-layout"),
    fallbackSelector: tid("dock-tools"),
    reveal: "dock-tools",
    highlights: ["Auto Layout: recompute geometry.", "Clear Pins: unpin, keep containment.", "Fit View (Ctrl+0): center diagram."],
    placement: "right",
    icon: IcoAutoLayout,
    iconCls: "p2a-tok"
  },
  {
    id: "setting-mcp-theme",
    title: "Setting: Display, MCP & Theme",
    description: "Switch node display mode, animated connectors, MCP approvals, and workspace theme.",
    targetSelector: tid("tools-menu-mcp-theme"),
    fallbackSelector: tid("dock-tools"),
    reveal: "dock-tools",
    highlights: [
      "Display: Node View (Icon/Card) & Animated Connectors toggle.",
      "MCP Inbox & Endpoint Token: approve external agent proposals.",
      "Appearance: Light, Dark or System."
    ],
    placement: "right",
    icon: IcoSliders,
    iconCls: "p2a-tind"
  },
  {
    id: "canvases-templates",
    title: "My Canvases & Templates",
    description: "Manage local SQLite canvases or pick from 50 AWS templates.",
    targetSelector: tid("document-dropdown"),
    fallbackSelector: tid("tour-target-docs"),
    reveal: "header-projects",
    highlights: ["My Canvases: switch, rename, copy, delete, + New.", "Templates: 50 AWS templates (5 groups, 3 levels)."],
    placement: "right",
    icon: IcoCloud,
    iconCls: "p2a-aws"
  },
  {
    id: "workbench-tools",
    title: "Tools Workbench",
    description: "Six integrated AWS analysis, IaC, and cost workbenches.",
    targetSelector: tid("workbench-tools-menu"),
    fallbackSelector: tid("workbench-tools-trigger"),
    reveal: "header-tools",
    highlights: [
      "Findings & Drift: Well-Architected + Auto-Fix, IaC diff & IDE editor.",
      "Terraform & Pricing: HCL/CFN/CDK, AI Enhance, live AWS pricing & What-If.",
      "Simulation & Discovery: bottlenecks, What-If & AWS SSO / MiniStack preview."
    ],
    placement: "right",
    icon: IcoShield,
    iconCls: "p2a-tok"
  },
  {
    id: "import-export",
    title: "Import & Export",
    description: "Import .p2a.yaml, Draw.io, Mermaid, Terraform or CloudFormation.",
    targetSelector: tid("export-dropdown"),
    fallbackSelector: tid("tour-target-io"),
    reveal: "header-export",
    highlights: [
      "Theme: Canvas, AWS Light, Dark, Print B&W.",
      "Current Page: SVG, PNG, PDF, Mermaid, Spec (.md) & Copy.",
      "All Pages: Draw.io, PDF, YAML/JSON & ZIP bundles."
    ],
    placement: "left",
    icon: IcoDownload,
    iconCls: "p2a-tinf"
  },
  {
    id: "api-keys-shortcuts",
    title: "API Keys & Shortcuts",
    description: "Manage AI providers and navigate with quick shortcuts.",
    targetSelector: tid("header-ai-models-btn"),
    highlights: [
      "API Keys: OpenAI, Gemini, Anthropic, Ollama, Bedrock.",
      "Ctrl+K: Command Palette; ?: Keyboard Shortcuts."
    ],
    placement: "bottom",
    icon: IcoCode,
    iconCls: "p2a-aws"
  }
];

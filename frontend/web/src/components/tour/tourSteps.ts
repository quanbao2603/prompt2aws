import type React from "react";

import {
  IcoCloud,
  IcoDownload,
  IcoGrid,
  IcoHistory,
  IcoNote,
  IcoPanel,
  IcoShield,
  IcoSliders,
  IcoSparkles,
  IcoUndo
} from "../SvgIcon";

export type TourPlacement = "right" | "bottom" | "left" | "top" | "center";

export type TourIconComponent = React.FC<{
  className?: string;
  style?: React.CSSProperties;
}>;

export interface TourStep {
  id: string;
  title: string;
  description: string;
  targetSelector: string;
  placement: TourPlacement;
  icon: TourIconComponent;
  iconCls: string;
}

export const TOUR_STEPS: readonly TourStep[] = [
  {
    id: "ai-architect",
    title: "AI Architect & Models",
    description:
      "Generate or patch AWS architectures from prompts or long specs with Preview -> Approve & Commit safety. Supports OpenAI, Gemini, Bedrock, local Ollama, and OpenAI/Anthropic-compatible BYOK (RAM-only secrets).",
    targetSelector: '[data-testid="dock-ai"]',
    placement: "right",
    icon: IcoSparkles,
    iconCls: "p2a-tind"
  },
  {
    id: "panels",
    title: "Panels: AWS Catalog & Outline",
    description:
      "Open the Panels menu to drag & drop official AWS service icons and containers from AWS Catalog, or search and jump to any node, container, or edge via Outline.",
    targetSelector: '[data-testid="dock-panel"]',
    placement: "right",
    icon: IcoPanel,
    iconCls: "p2a-tok"
  },
  {
    id: "annotations",
    title: "Annotations (Note, Callout & Legend)",
    description:
      "Add Sticky Notes, Callouts, and Legend Boxes for presentations and architecture reviews. Annotations stay separate from AWS validation/IaC while exporting cleanly to SVG, PNG, and Draw.io.",
    targetSelector: '[data-testid="dock-add-annotation"]',
    placement: "right",
    icon: IcoNote,
    iconCls: "p2a-twarn"
  },
  {
    id: "edit-controls",
    title: "Undo, Redo & Manual Pinning",
    description:
      "Use Undo (Ctrl+Z), Redo (Ctrl+Y), and Delete (Del) backed by Rust version history. Dragging nodes manually pins coordinates in layout overrides so future AI patches preserve your layout.",
    targetSelector: '[data-testid="dock-edit-group"]',
    placement: "right",
    icon: IcoUndo,
    iconCls: "p2a-tinf"
  },
  {
    id: "view-controls",
    title: "Snap Grid & MiniMap",
    description:
      "Toggle 20x20px Snap-to-Grid for crisp manual alignment, and enable MiniMap to navigate large multi-tier AWS architectures effortlessly.",
    targetSelector: '[data-testid="dock-view-group"]',
    placement: "right",
    icon: IcoGrid,
    iconCls: "p2a-twarn"
  },
  {
    id: "canvas-tools",
    title: "Canvas Tools, Properties & Theme",
    description:
      "Run deterministic Rust Auto Layout, Clear Pins without altering containment, Fit View (Ctrl+0), inspect Properties of selected elements, and switch Light, Dark, or System appearance.",
    targetSelector: '[data-testid="dock-tools"]',
    placement: "right",
    icon: IcoSliders,
    iconCls: "p2a-tind"
  },
  {
    id: "canvases-samples",
    title: "My Canvases & AWS Samples",
    description:
      "Switch between local SQLite projects, create or duplicate canvases, or load curated AWS starter architectures from + Sample in one click.",
    targetSelector: '[data-testid="tour-target-docs"]',
    placement: "bottom",
    icon: IcoCloud,
    iconCls: "p2a-aws"
  },
  {
    id: "workbench-tools",
    title: "Workbench Analysis & IaC",
    description:
      "Open Well-Architected 6-pillar Findings with 1-click Auto-Fix, Drift detection, Terraform/CloudFormation/CDK generation, Cost Pricing, Simulation, and AWS Discovery.",
    targetSelector: '[data-testid="workbench-tools-trigger"]',
    placement: "bottom",
    icon: IcoShield,
    iconCls: "p2a-tok"
  },
  {
    id: "import-export",
    title: "Import & Multi-Format Export",
    description:
      "Import .p2a.yaml, Draw.io XML, Terraform, or CloudFormation files, and export crisp SVG, PNG, Draw.io (.xml), Mermaid, YAML/JSON, or multi-page ZIP bundles.",
    targetSelector: '[data-testid="tour-target-io"]',
    placement: "bottom",
    icon: IcoDownload,
    iconCls: "p2a-tinf"
  },
  {
    id: "history-mcp",
    title: "History, MCP Inbox & Shortcuts",
    description:
      "Inspect version diffs & restore snapshots, review AI agent proposals via MCP Inbox, press Ctrl+K for Command Palette, or press ? for all keyboard shortcuts.",
    targetSelector: '[data-testid="tour-target-settings"]',
    placement: "bottom",
    icon: IcoHistory,
    iconCls: "p2a-tind"
  }
];

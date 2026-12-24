import React from "react";

import type { AnnotationKind } from "../../../api/types";
import { IcoChevron, IcoCloudImport, IcoLayers, IcoNote, IcoServer, IcoSparkles } from "../../SvgIcon";

const IcoAskChat: React.FC<{ className?: string }> = ({ className }) => (
  <svg viewBox="0 0 16 16" className={className} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M3.5 2h9A1.5 1.5 0 0 1 14 3.5v6.5a1.5 1.5 0 0 1-1.5 1.5H5.5L2 14V3.5A1.5 1.5 0 0 1 3.5 2ZM6.6 5.1a1.45 1.45 0 0 1 2.85.45c0 .95-1.45 1.15-1.45 1.95M8 9.6h.01" />
  </svg>
);

export type LeftDockPanel = "ai" | "catalog" | "outline" | null;

const PANEL_ITEMS: ReadonlyArray<{
  id: "catalog" | "outline";
  label: string;
  Icon: React.FC<{ className?: string }>;
  iconCls: string;
}> = [
  { id: "catalog", label: "AWS Catalog", Icon: IcoServer, iconCls: "p2a-tok" },
  { id: "outline", label: "Outline", Icon: IcoLayers, iconCls: "p2a-tind" }
];

const ANNOTATION_ITEMS: ReadonlyArray<{ kind: AnnotationKind; label: string; hint: string }> = [
  { kind: "note", label: "Sticky Note", hint: "Freeform reminder" },
  { kind: "callout", label: "Callout", hint: "Highlight design decision" },
  { kind: "legend", label: "Legend Box", hint: "Key / color reference" }
];

export interface CanvasDockPanelMenuProps {
  leftPanel: LeftDockPanel;
  askPanelOpen: boolean;
  awsImportOpen: boolean;
  ministackOpen: boolean;
  hasActiveDoc: boolean;
  busy: boolean;
  annMenuOpen: boolean;
  onToggleAnnMenu: () => void;
  onClosePanelMenu: () => void;
  onToggleLeftPanel: (panel: "ai" | "catalog" | "outline") => void;
  onToggleAskPanel?: () => void;
  onAddAnnotation?: (kind: AnnotationKind) => void;
  onOpenAwsImport?: () => void;
  onOpenMermaidImport?: () => void;
  onOpenMinistack?: () => void;
}

export const CanvasDockPanelMenu: React.FC<CanvasDockPanelMenuProps> = ({
  leftPanel,
  askPanelOpen,
  awsImportOpen,
  ministackOpen,
  hasActiveDoc,
  busy,
  annMenuOpen,
  onToggleAnnMenu,
  onClosePanelMenu,
  onToggleLeftPanel,
  onToggleAskPanel,
  onAddAnnotation,
  onOpenAwsImport,
  onOpenMermaidImport,
  onOpenMinistack
}) => (
  <div
    role="menu"
    aria-label="Panels menu"
    data-testid="panel-menu"
    className="p2a-drawer p2a-sh absolute top-0 left-full z-50 ml-3.5 w-64 overflow-hidden rounded-2xl border py-1.5"
  >
    <div className="p2a-bdr p2a-muted border-b px-4 py-2 text-[11px] font-bold tracking-wider uppercase">
      Panels
    </div>
    <div data-testid="dock-ai-group" className="py-1">
      <button
        type="button"
        role="menuitem"
        data-testid="dock-ai"
        aria-label="AI Architect"
        aria-current={leftPanel === "ai" ? "true" : undefined}
        onClick={() => { onClosePanelMenu(); onToggleLeftPanel("ai"); }}
        className={`p2a-dock-row p2a-hov p2a-txt ${leftPanel === "ai" ? "p2a-bg-a" : ""}`}
      >
        <IcoSparkles className="p2a-aws h-4 w-4 shrink-0" />
        <span className="flex-1">AI Architect</span>
        <span className="p2a-muted text-[11px] font-normal">Build</span>
        {leftPanel === "ai" ? <span className="h-1.5 w-1.5 rounded-full bg-amber-400" /> : null}
      </button>
      {onToggleAskPanel ? (
        <button
          type="button"
          role="menuitem"
          data-testid="dock-ask-ai"
          aria-label="Ask AI"
          aria-current={askPanelOpen ? "true" : undefined}
          onClick={() => { onClosePanelMenu(); onToggleAskPanel(); }}
          className={`p2a-dock-row p2a-hov p2a-txt ${askPanelOpen ? "p2a-bg-a" : ""}`}
        >
          <IcoAskChat className="p2a-tinf h-4 w-4 shrink-0" />
          <span className="flex-1">Ask AI</span>
          <span className="p2a-muted text-[11px] font-normal">Ask</span>
          {askPanelOpen ? <span className="h-1.5 w-1.5 rounded-full bg-sky-400" /> : null}
        </button>
      ) : null}
    </div>
    <div data-testid="panel-menu-browse" className="p2a-bdr border-t py-1">
      {PANEL_ITEMS.map(({ id, label, Icon, iconCls }) => {
        const active = leftPanel === id;
        return (
          <button
            key={id}
            type="button"
            role="menuitem"
            data-testid={`panel-menu-${id}`}
            aria-current={active ? "true" : undefined}
            onClick={() => { onClosePanelMenu(); onToggleLeftPanel(id); }}
            className={`p2a-dock-row p2a-hov p2a-txt ${active ? "p2a-bg-a" : ""}`}
          >
            <Icon className={`h-4 w-4 shrink-0 ${iconCls}`} />
            <span className="flex-1">{label}</span>
            {active ? <span className="h-1.5 w-1.5 rounded-full bg-amber-400" /> : null}
          </button>
        );
      })}
    </div>
    {onAddAnnotation || onOpenAwsImport || onOpenMermaidImport ? (
      <div className="p2a-bdr border-t py-1">
        {onAddAnnotation ? (
          <div data-testid="panel-menu-annotations">
            <button
              type="button"
              role="menuitem"
              data-testid="dock-add-annotation"
              aria-label="Add Annotation"
              aria-expanded={annMenuOpen}
              disabled={busy}
              onClick={onToggleAnnMenu}
              className="p2a-dock-row p2a-hov p2a-txt"
            >
              <IcoNote className="p2a-twarn h-4 w-4 shrink-0" />
              <span className="flex-1">Add Annotation</span>
              <IcoChevron className={`p2a-muted h-3.5 w-3.5 shrink-0 transition-transform ${annMenuOpen ? "rotate-180" : ""}`} />
            </button>
            {annMenuOpen ? (
              <div data-testid="annotation-add-menu" className="p2a-bg-ch mx-2 mb-1 rounded-xl p-1">
                {ANNOTATION_ITEMS.map((item) => (
                  <button
                    key={item.kind}
                    type="button"
                    role="menuitem"
                    data-testid={`add-annotation-${item.kind}`}
                    disabled={busy}
                    onClick={() => { onClosePanelMenu(); onAddAnnotation(item.kind); }}
                    className="p2a-mitem flex-col items-start gap-0 disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    <span className="font-medium">{item.label}</span>
                    <span className="p2a-xs p2a-muted">{item.hint}</span>
                  </button>
                ))}
              </div>
            ) : null}
          </div>
        ) : null}
        {onOpenAwsImport ? (
          <button
            type="button"
            role="menuitem"
            data-testid="dock-aws-import"
            aria-label="Import from AWS"
            aria-current={awsImportOpen ? "true" : undefined}
            onClick={() => { onClosePanelMenu(); onOpenAwsImport(); }}
            className={`p2a-dock-row p2a-hov p2a-txt ${awsImportOpen ? "p2a-bg-a" : ""}`}
          >
            <IcoCloudImport className="p2a-aws h-4 w-4 shrink-0" />
            <span className="flex-1 whitespace-nowrap">Import from AWS</span>
            <span className="p2a-muted text-[11px] font-normal">AWS</span>
            {awsImportOpen ? <span className="h-1.5 w-1.5 rounded-full bg-amber-400" /> : null}
          </button>
        ) : null}
        {onOpenMermaidImport ? (
          <button
            type="button"
            role="menuitem"
            data-testid="dock-mermaid-import"
            aria-label="Import Mermaid (.mmd)"
            onClick={() => { onClosePanelMenu(); onOpenMermaidImport(); }}
            className="p2a-dock-row p2a-hov p2a-txt"
          >
            <IcoCloudImport className="p2a-tind h-4 w-4 shrink-0" />
            <span className="flex-1 whitespace-nowrap">Import Mermaid (.mmd)</span>
            <span className="p2a-muted text-[11px] font-normal">Paste</span>
          </button>
        ) : null}
        {onOpenMinistack ? (
          <button
            type="button"
            role="menuitem"
            data-testid="dock-ministack-sandbox"
            aria-label="MiniStack Local Sandbox"
            aria-current={ministackOpen ? "true" : undefined}
            disabled={!hasActiveDoc}
            onClick={() => { onClosePanelMenu(); onOpenMinistack(); }}
            className={`p2a-dock-row p2a-hov p2a-txt ${ministackOpen ? "p2a-bg-a" : ""}`}
          >
            <IcoServer className="p2a-tok h-4 w-4 shrink-0" />
            <span className="flex-1 whitespace-nowrap">MiniStack Sandbox</span>
            <span className="p2a-muted text-[11px] font-normal">Local</span>
            {ministackOpen ? <span className="h-1.5 w-1.5 rounded-full bg-emerald-400" /> : null}
          </button>
        ) : null}
      </div>
    ) : null}
  </div>
);

import React, { useCallback, useRef, useState } from "react";

import brandLogoUrl from "../../assets/logo.svg?no-inline";
import { IcoChevron, IcoDownload, IcoHistory, IcoLayers, IcoSliders, IcoSparkles, IcoUndo } from "../SvgIcon";

import { ToolsDropdown } from "./ToolsDropdown";

import type {
  DocumentSummary,
  ExportBundleFormat,
  ExportFormat,
  ExportThemePreset,
  NetworkState,
  SampleId,
  ThemePreset,
  WorkbenchTab
} from "../../api/types";
import { useOutsideClick } from "../../hooks/useOutsideClick";
import { DocumentMenu } from "./DocumentMenu";
import { ExportMenu } from "./ExportMenu";
import { SampleMenu } from "./SampleMenu";
import { SettingsMenu } from "./SettingsMenu";

export interface TopToolbarProps {
  documents: DocumentSummary[];
  activeDocId: string;
  activeDocTitle?: string;
  revision: number;
  networkState: NetworkState;
  catalogMode: string;
  theme: ThemePreset;
  activeTab: WorkbenchTab;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  isExampleDoc?: boolean;
  pageCount?: number;
  onSelectDocument: (id: string) => void;
  onRenameDocument?: (id: string, title: string) => void;
  onDuplicateDocument?: (id: string) => void;
  onDeleteDocument?: (id: string, expectedRevision: number) => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
  onSaveCopy?: () => void;
  onTriggerImport: () => void;
  onOpenAiGenerate: () => void;
  onUndo: () => void;
  onRedo: () => void;
  onThemeChange: (theme: ThemePreset) => void;
  onTabChange: (tab: WorkbenchTab) => void;
  onExport: (
    format: ExportFormat,
    scale?: number,
    filenameExt?: string,
    themeOverride?: ExportThemePreset
  ) => void;
  onExportBundle?: (
    format: ExportBundleFormat,
    scale?: number,
    themeOverride?: ExportThemePreset
  ) => void;
  onOpenVersions: () => void;
  onToggleAiDrawer: () => void;
  onOpenShortcuts?: () => void;
  mcpPendingCount?: number;
  onOpenMcpInbox?: () => void;
  onGoHome?: () => void;
}

const TOOL_LABELS: Record<Exclude<WorkbenchTab, "canvas">, string> = {
  findings: "Findings", drift: "Drift", terraform: "Terraform",
  pricing: "Pricing", simulation: "Simulation", discovery: "Discovery"
};

type OpenMenu = "projects" | "sample" | "tools" | "export" | "settings" | null;

export const TopToolbar: React.FC<TopToolbarProps> = ({
  documents,
  activeDocId,
  activeDocTitle = "",
  revision,
  networkState,
  catalogMode,
  theme,
  activeTab,
  canUndo,
  canRedo,
  busy,
  isExampleDoc = false,
  pageCount = 1,
  onSelectDocument,
  onRenameDocument,
  onDuplicateDocument,
  onDeleteDocument,
  onCreateSample,
  onSaveCopy,
  onTriggerImport,
  onOpenAiGenerate,
  onUndo,
  onRedo,
  onThemeChange,
  onTabChange,
  onExport,
  onExportBundle,
  onOpenVersions,
  onToggleAiDrawer,
  onOpenShortcuts,
  mcpPendingCount = 0,
  onOpenMcpInbox,
  onGoHome
}) => {
  const [openMenu, setOpenMenu] = useState<OpenMenu>(null);
  const [editingDocId, setEditingDocId] = useState<string | null>(null);
  const headerRef = useRef<HTMLElement | null>(null);

  const closeMenus = useCallback(() => setOpenMenu(null), []);
  const handleEscape = useCallback(() => {
    if (editingDocId) {
      setEditingDocId(null);
    } else {
      setOpenMenu(null);
    }
  }, [editingDocId]);

  useOutsideClick(headerRef, openMenu !== null, closeMenus, handleEscape);

  const toggleMenu = (menu: Exclude<OpenMenu, null>) => {
    setOpenMenu((prev) => (prev === menu ? null : menu));
  };

  const activeToolLabel = activeTab !== "canvas" ? TOOL_LABELS[activeTab] : null;

  return (
    <header
      ref={headerRef}
      className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-slate-700 p2a-navy px-3"
    >
      <div className="flex min-w-0 items-center gap-2">
        <button
          type="button"
          disabled={busy}
          onClick={() => { closeMenus(); onGoHome?.(); }}
          title="Return to Home"
          aria-label="prompt2aws Home"
          className="flex shrink-0 cursor-pointer items-center gap-1.5 rounded px-1.5 py-0.5 text-left transition-colors hover:bg-slate-800 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-amber-400 disabled:opacity-60"
        >
          <img src={brandLogoUrl} alt="" aria-hidden="true" className="h-8 w-8 shrink-0" />
          <span className="whitespace-nowrap text-sm font-bold tracking-tight">prompt2aws</span>
        </button>

        <DocumentMenu
          documents={documents}
          activeDocId={activeDocId}
          activeDocTitle={activeDocTitle}
          revision={revision}
          busy={busy}
          isExampleDoc={isExampleDoc}
          open={openMenu === "projects"}
          onToggle={() => toggleMenu("projects")}
          onClose={closeMenus}
          onSelectDocument={onSelectDocument}
          onRenameDocument={onRenameDocument}
          onDuplicateDocument={onDuplicateDocument}
          onDeleteDocument={onDeleteDocument}
          onCreateSample={onCreateSample}
          onSaveCopy={onSaveCopy}
          editingDocId={editingDocId}
          onEditingDocIdChange={setEditingDocId}
        />

        <SampleMenu
          busy={busy}
          open={openMenu === "sample"}
          onToggle={() => toggleMenu("sample")}
          onClose={closeMenus}
          onCreateSample={onCreateSample}
        />

        {isExampleDoc && onSaveCopy ? (
          <button
            type="button"
            disabled={busy}
            onClick={onSaveCopy}
            title="Save a persistent copy of this example so edits survive reload"
            className="p2a-tbtn bg-emerald-600 text-white hover:bg-emerald-500"
          >
            Save Copy
          </button>
        ) : null}

        <div className="flex shrink-0 items-center rounded bg-slate-800 p-0.5">
          {([
            ["Undo", "Undo (Ctrl+Z)", !canUndo || busy, onUndo, ""],
            ["Redo", "Redo (Ctrl+Shift+Z)", !canRedo || busy, onRedo, "p2a-flip"]
          ] as const).map(([lbl, ttl, dis, fn, cls]) => (
            <button key={lbl} type="button" disabled={dis} onClick={fn} title={ttl} aria-label={lbl} className="rounded p-1 text-slate-200 hover:bg-slate-700 disabled:opacity-40">
              <IcoUndo className={`h-3.5 w-3.5 ${cls}`} />
            </button>
          ))}
        </div>
      </div>

      <nav
        aria-label="Workbench views"
        className="flex shrink-0 items-center gap-1 rounded-lg bg-slate-800 p-0.5"
      >
        <button
          type="button"
          onClick={() => {
            closeMenus();
            onTabChange("canvas");
          }}
          className={`p2a-tbtn p2a-tr gap-1.5 rounded-md ${
            activeTab === "canvas"
              ? "p2a-bg-aws"
              : "text-slate-300 hover:bg-slate-700 hover:text-white"
          }`}
        >
          <IcoLayers className="h-3.5 w-3.5 shrink-0" />
          Canvas
        </button>

        <div className="relative shrink-0">
          <button
            type="button"
            aria-haspopup="menu"
            aria-expanded={openMenu === "tools"}
            data-testid="workbench-tools-trigger"
            onClick={() => toggleMenu("tools")}
            className={`p2a-tbtn p2a-tr gap-1.5 rounded-md ${
              activeToolLabel
                ? "p2a-bg-aws"
                : "text-slate-300 hover:bg-slate-700 hover:text-white"
            }`}
          >
            <IcoSliders className="h-3.5 w-3.5 shrink-0" />
            <span>{activeToolLabel ?? "Tools"}</span>
            <IcoChevron className="h-3 w-3 shrink-0" />
          </button>
          {openMenu === "tools" ? (
            <ToolsDropdown activeTab={activeTab} onClose={closeMenus} onTabChange={onTabChange} />
          ) : null}
        </div>
      </nav>

      <div className="flex shrink-0 items-center gap-1.5">
        <button type="button" disabled={busy} onClick={onTriggerImport} title="Import YAML, JSON, Draw.io, Terraform, or CFN" className="p2a-tbtn p2a-tbtn-slate">
          <IcoDownload className="h-3.5 w-3.5 shrink-0 rotate-180" />
          <span>Import</span>
        </button>

        <ExportMenu
          disabled={!activeDocId || busy}
          open={openMenu === "export"}
          pageCount={pageCount}
          onToggle={() => toggleMenu("export")}
          onClose={closeMenus}
          onExport={onExport}
          onExportBundle={onExportBundle}
        />

        <SettingsMenu
          activeDocId={activeDocId}
          revision={revision}
          theme={theme}
          open={openMenu === "settings"}
          onToggle={() => toggleMenu("settings")}
          onClose={closeMenus}
          onThemeChange={onThemeChange}
          onOpenVersions={onOpenVersions}
          onToggleAiDrawer={onToggleAiDrawer}
          onOpenShortcuts={onOpenShortcuts}
        />

        {onOpenMcpInbox ? (
          <button
            type="button"
            data-testid="mcp-inbox-button"
            onClick={() => {
              closeMenus();
              onOpenMcpInbox();
            }}
            aria-label={`MCP Approval Inbox (${mcpPendingCount} pending)`}
            title="Review & approve MCP agent proposals"
            className={`p2a-tbtn p2a-tr px-2 ${
              mcpPendingCount > 0
                ? "border border-amber-400/50 bg-amber-500/20 text-amber-300 hover:bg-amber-500/30"
                : "bg-slate-700 text-slate-200 hover:bg-slate-600"
            }`}
          >
            <IcoHistory className="h-3.5 w-3.5 shrink-0" />
            <span>MCP</span>
            {mcpPendingCount > 0 ? (
              <span className="rounded-full bg-amber-400 px-1.5 p2a-xs font-bold text-slate-950">
                {mcpPendingCount}
              </span>
            ) : null}
          </button>
        ) : null}

        <button
          type="button"
          onClick={onOpenAiGenerate}
          className="p2a-tbtn p2a-bg-aws font-semibold hover:bg-amber-400"
        >
          <IcoSparkles className="h-3.5 w-3.5 shrink-0" />
          <span>AI</span>
        </button>

        <span
          title={`Network: ${networkState} | Catalog: ${catalogMode}`}
          className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded-full bg-emerald-500/20 px-2.5 p2a-sm font-medium text-emerald-300"
        >
          {networkState}
        </span>
      </div>
    </header>
  );
};

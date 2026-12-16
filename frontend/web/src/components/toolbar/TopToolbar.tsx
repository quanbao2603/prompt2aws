import React, { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";

import brandLogoUrl from "../../assets/logo.svg?no-inline";
import { IcoChevron, IcoDownload, IcoHistory, IcoLayers, IcoSliders, IcoSparkles, IcoUndo } from "../SvgIcon";

const ToolsDropdown = lazy(() =>
  import("./ToolsDropdown").then((m) => ({ default: m.ToolsDropdown }))
);

import type {
  CopyableExportFormat,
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

export interface ToolbarDocumentState {
  documents: DocumentSummary[];
  activeDocId: string;
  activeDocTitle?: string;
  revision: number;
  isExampleDoc?: boolean;
  pageCount?: number;
}

export interface ToolbarStatusState {
  networkState: NetworkState;
  catalogMode: string;
  busy: boolean;
  mcpPendingCount?: number;
}

export interface ToolbarUiState {
  theme: ThemePreset;
  activeTab: WorkbenchTab;
  canUndo: boolean;
  canRedo: boolean;
}

export interface ToolbarDocumentActions {
  onSelectDocument: (id: string) => void;
  onRenameDocument?: (id: string, title: string) => void;
  onDuplicateDocument?: (id: string) => void;
  onDeleteDocument?: (id: string, expectedRevision: number) => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
  onSaveCopy?: () => void;
  onTriggerImport: () => void;
}

export interface ToolbarExportActions {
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
  onCopyExport?: (format: CopyableExportFormat, themeOverride?: ExportThemePreset) => void;
}

export interface ToolbarNavActions {
  onUndo: () => void;
  onRedo: () => void;
  onThemeChange: (theme: ThemePreset) => void;
  onTabChange: (tab: WorkbenchTab) => void;
  onOpenAiGenerate: () => void;
  onOpenVersions: () => void;
  onToggleAiDrawer: () => void;
  onOpenShortcuts?: () => void;
  onOpenMcpToken?: () => void;
  onOpenMcpInbox?: () => void;
  onGoHome?: () => void;
}

export interface TopToolbarProps {
  docState: ToolbarDocumentState;
  status: ToolbarStatusState;
  uiState: ToolbarUiState;
  docActions: ToolbarDocumentActions;
  exportActions: ToolbarExportActions;
  navActions: ToolbarNavActions;
}

type OpenMenu = "projects" | "sample" | "tools" | "export" | "settings" | null;

let cachedTabLabels: ReadonlyMap<WorkbenchTab, string> | null = null;
const loadTabLabels = (): Promise<ReadonlyMap<WorkbenchTab, string>> =>
  import("../workbench/tabRegistry").then((m) => {
    const map = new Map<WorkbenchTab, string>(
      m.WORKBENCH_TAB_REGISTRY.map((entry) => [entry.id, entry.label])
    );
    cachedTabLabels = map;
    return map;
  });

export const TopToolbar: React.FC<TopToolbarProps> = ({
  docState,
  status,
  uiState,
  docActions,
  exportActions,
  navActions
}) => {
  const {
    documents,
    activeDocId,
    activeDocTitle = "",
    revision,
    isExampleDoc = false,
    pageCount = 1
  } = docState;
  const { networkState, catalogMode, busy, mcpPendingCount = 0 } = status;
  const { activeTab, canUndo, canRedo } = uiState;

  const [openMenu, setOpenMenu] = useState<OpenMenu>(null);
  const [editingDocId, setEditingDocId] = useState<string | null>(null);
  const [tabLabels, setTabLabels] = useState<ReadonlyMap<WorkbenchTab, string> | null>(
    () => cachedTabLabels
  );
  const headerRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (activeTab === "canvas" || tabLabels) return;
    let cancelled = false;
    void loadTabLabels().then((map) => {
      if (!cancelled) setTabLabels(map);
    });
    return () => {
      cancelled = true;
    };
  }, [activeTab, tabLabels]);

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

  const isToolTabActive = activeTab !== "canvas";
  const activeToolLabel = isToolTabActive ? (tabLabels?.get(activeTab) ?? null) : null;

  return (
    <header
      ref={headerRef}
      className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-slate-600 p2a-navy px-3"
    >
      <div className="flex min-w-0 items-center gap-2">
        <button
          type="button"
          disabled={busy}
          onClick={() => { closeMenus(); navActions.onGoHome?.(); }}
          title="Return to Home"
          aria-label="prompt2aws Home"
          className="p2a-tr flex shrink-0 cursor-pointer items-center gap-1.5 rounded px-1.5 py-0.5 text-left hover:bg-slate-800 disabled:opacity-40"
        >
          <img src={brandLogoUrl} alt="" aria-hidden="true" className="h-8 w-8 shrink-0" />
          <span className="whitespace-nowrap text-sm font-bold tracking-tight">prompt2aws</span>
        </button>

        <div data-testid="tour-target-docs" className="flex min-w-0 items-center gap-2">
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
            onSelectDocument={docActions.onSelectDocument}
            onRenameDocument={docActions.onRenameDocument}
            onDuplicateDocument={docActions.onDuplicateDocument}
            onDeleteDocument={docActions.onDeleteDocument}
            onCreateSample={docActions.onCreateSample}
            onSaveCopy={docActions.onSaveCopy}
            editingDocId={editingDocId}
            onEditingDocIdChange={setEditingDocId}
          />

          <SampleMenu
            busy={busy}
            open={openMenu === "sample"}
            onToggle={() => toggleMenu("sample")}
            onClose={closeMenus}
            onCreateSample={docActions.onCreateSample}
          />
        </div>

        {isExampleDoc && docActions.onSaveCopy ? (
          <button
            type="button"
            disabled={busy}
            onClick={docActions.onSaveCopy}
            title="Save persistent copy"
            className="p2a-tbtn p2a-btn-emerald"
          >
            Save Copy
          </button>
        ) : null}

        <div className="flex shrink-0 items-center rounded bg-slate-800 p-0.5">
          {([
            ["Undo", "Undo (Ctrl+Z)", !canUndo || busy, navActions.onUndo, ""],
            ["Redo", "Redo (Ctrl+Y)", !canRedo || busy, navActions.onRedo, "p2a-flip"]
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
            navActions.onTabChange("canvas");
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
              isToolTabActive
                ? "p2a-bg-aws"
                : "text-slate-300 hover:bg-slate-700 hover:text-white"
            }`}
          >
            <IcoSliders className="h-3.5 w-3.5 shrink-0" />
            <span>{activeToolLabel ?? "Tools"}</span>
            <IcoChevron className="h-3 w-3 shrink-0" />
          </button>
          {openMenu === "tools" ? (
            <Suspense fallback={null}>
              <ToolsDropdown activeTab={activeTab} onClose={closeMenus} onTabChange={navActions.onTabChange} />
            </Suspense>
          ) : null}
        </div>
      </nav>

      <div className="flex shrink-0 items-center gap-1.5">
        <div data-testid="tour-target-io" className="flex shrink-0 items-center gap-1.5">
          <button type="button" disabled={busy} onClick={docActions.onTriggerImport} title="Import diagram or IaC" className="p2a-tbtn p2a-tbtn-slate">
            <IcoDownload className="h-3.5 w-3.5 shrink-0" style={{ transform: "rotate(180deg)" }} />
            <span>Import</span>
          </button>

          <ExportMenu
            disabled={!activeDocId || busy}
            open={openMenu === "export"}
            pageCount={pageCount}
            onToggle={() => toggleMenu("export")}
            onClose={closeMenus}
            onExport={exportActions.onExport}
            onExportBundle={exportActions.onExportBundle}
            onCopyExport={exportActions.onCopyExport}
          />
        </div>

        <div data-testid="tour-target-settings" className="flex shrink-0 items-center gap-1.5">
          <SettingsMenu
            activeDocId={activeDocId}
            revision={revision}
            open={openMenu === "settings"}
            onToggle={() => toggleMenu("settings")}
            onClose={closeMenus}
            onOpenVersions={navActions.onOpenVersions}
            onToggleAiDrawer={navActions.onToggleAiDrawer}
            onOpenShortcuts={navActions.onOpenShortcuts}
            onOpenMcpToken={navActions.onOpenMcpToken}
          />

          {navActions.onOpenMcpInbox ? (
            <button
              type="button"
              data-testid="mcp-inbox-button"
              onClick={() => {
                closeMenus();
                navActions.onOpenMcpInbox?.();
              }}
              aria-label={`MCP Approval Inbox (${mcpPendingCount} pending)`}
              title="MCP approval inbox"
              className={`p2a-tbtn p2a-tr px-2 ${
                mcpPendingCount > 0
                  ? "p2a-btn-accent border"
                  : "bg-slate-700 text-slate-200 hover:bg-slate-800"
              }`}
            >
              <IcoHistory className="h-3.5 w-3.5 shrink-0" />
              <span>MCP</span>
              {mcpPendingCount > 0 ? (
                <span className="p2a-bg-aws rounded-full px-1.5 p2a-xs font-bold">
                  {mcpPendingCount}
                </span>
              ) : null}
            </button>
          ) : null}
        </div>

        <button
          type="button"
          onClick={navActions.onOpenAiGenerate}
          className="p2a-tbtn p2a-bg-aws font-semibold hover:opacity-90"
        >
          <IcoSparkles className="h-3.5 w-3.5 shrink-0" />
          <span>AI</span>
        </button>

        <span
          title={`Network: ${networkState} | Catalog: ${catalogMode}`}
          className="p2a-badge-success inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded-full border px-2.5 p2a-sm font-medium"
        >
          {networkState}
        </span>
      </div>
    </header>
  );
};

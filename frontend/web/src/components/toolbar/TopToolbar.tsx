import React, { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";

import brandLogoUrl from "../../assets/logo.svg?no-inline";
import { IcoChevron, IcoDownload, IcoLayers, IcoLock, IcoRefresh, IcoSliders } from "../SvgIcon";

const ToolsDropdown = lazy(() =>
  import("./ToolsDropdown").then((m) => ({ default: m.ToolsDropdown }))
);

import type {
  CopyableExportFormat,
  DocumentSummary,
  ExportBundleFormat,
  ExportFormat,
  ExportThemePreset,
  SampleId,
  SampleTemplateCatalogEntry,
  ThemePreset,
  WorkbenchTab
} from "../../api/types";
import type { IconLoaderPort } from "../../api/client";
import { useOutsideClick } from "../../hooks/useOutsideClick";
import type { TourRevealTarget } from "../tour/tourSteps";
import { DocumentMenu } from "./DocumentMenu";
import { ExportMenu } from "./ExportMenu";
import { SampleMenu } from "./SampleMenu";

export interface ToolbarDocumentState {
  documents: DocumentSummary[];
  activeDocId: string;
  activeDocTitle?: string;
  revision: number;
  isExampleDoc?: boolean;
  pageCount?: number;
}

export interface ToolbarStatusState {
  busy: boolean;
  customModelCount?: number;
  updateAvailable?: boolean;
  updateLatestVersion?: string | null;
}

export interface ToolbarUiState {
  theme: ThemePreset;
  activeTab: WorkbenchTab;
  tourReveal?: TourRevealTarget;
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
  onOpenArchitectureSpec?: () => void;
}

export interface ToolbarNavActions {
  onThemeChange: (theme: ThemePreset) => void;
  onTabChange: (tab: WorkbenchTab) => void;
  onOpenAiModels: () => void;
  onOpenUpdateModal?: () => void;
  onGoHome?: () => void;
}

export interface ToolbarTemplatesConfig {
  iconLoader?: IconLoaderPort | null;
  catalogRevision?: number;
  listSamples?: () => Promise<SampleTemplateCatalogEntry[]>;
}

export interface TopToolbarProps {
  docState: ToolbarDocumentState;
  status: ToolbarStatusState;
  uiState: ToolbarUiState;
  docActions: ToolbarDocumentActions;
  exportActions: ToolbarExportActions;
  navActions: ToolbarNavActions;
  templates?: ToolbarTemplatesConfig;
}

type OpenMenu = "projects" | "sample" | "tools" | "export" | null;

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
  navActions,
  templates
}) => {
  const {
    documents,
    activeDocId,
    activeDocTitle = "",
    isExampleDoc = false,
    pageCount = 1
  } = docState;
  const { busy, customModelCount = 0, updateAvailable = false, updateLatestVersion = null } = status;
  const { activeTab, tourReveal = null } = uiState;

  const [openMenu, setOpenMenu] = useState<OpenMenu>(null);
  const [editingDocId, setEditingDocId] = useState<string | null>(null);
  const [tabLabels, setTabLabels] = useState<ReadonlyMap<WorkbenchTab, string> | null>(
    () => cachedTabLabels
  );
  const headerRef = useRef<HTMLElement | null>(null);
  const forcedMenu: OpenMenu =
    tourReveal === "header-projects"
      ? "projects"
      : tourReveal === "header-tools"
        ? "tools"
        : tourReveal === "header-export" && activeDocId
          ? "export"
          : null;
  const activeMenu = forcedMenu ?? openMenu;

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

  useOutsideClick(headerRef, openMenu !== null && forcedMenu === null, closeMenus, handleEscape);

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
            busy={busy}
            isExampleDoc={isExampleDoc}
            open={activeMenu === "projects"}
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
            open={activeMenu === "sample"}
            onToggle={() => toggleMenu("sample")}
            onClose={closeMenus}
            onCreateSample={docActions.onCreateSample}
            iconLoader={templates?.iconLoader}
            catalogRevision={templates?.catalogRevision}
            listSamples={templates?.listSamples}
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
            aria-expanded={activeMenu === "tools"}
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
          {activeMenu === "tools" ? (
            <Suspense fallback={null}>
              <ToolsDropdown activeTab={activeTab} onClose={closeMenus} onTabChange={navActions.onTabChange} />
            </Suspense>
          ) : null}
        </div>
      </nav>

      <div className="flex shrink-0 items-center gap-1.5">
        {navActions.onOpenUpdateModal ? (
          <button
            type="button"
            data-testid="header-update-btn"
            aria-label={updateAvailable ? `Update available: ${updateLatestVersion ?? "new release"}` : "Check for updates"}
            title={
              updateAvailable
                ? `New version ${updateLatestVersion ?? ""} available — click to Update & Restart`.trim()
                : "Check for Updates"
            }
            onClick={() => {
              closeMenus();
              navActions.onOpenUpdateModal?.();
            }}
            className={
              updateAvailable
                ? "p2a-tbtn p2a-btn-emerald font-semibold"
                : "p2a-tbtn p2a-tbtn-slate"
            }
          >
            {updateAvailable ? (
              <span className="relative flex h-2 w-2 shrink-0" aria-hidden="true" data-testid="header-update-dot">
                <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-white opacity-75 motion-reduce:hidden" />
                <span className="relative inline-flex h-2 w-2 rounded-full bg-white" />
              </span>
            ) : (
              <IcoRefresh className="h-3.5 w-3.5 shrink-0" />
            )}
            <span>{updateAvailable && updateLatestVersion ? `Update ${updateLatestVersion}` : "Update"}</span>
          </button>
        ) : null}
        <div data-testid="tour-target-io" className="flex shrink-0 items-center gap-1.5">
          <button type="button" disabled={busy} onClick={docActions.onTriggerImport} title="Import diagram or IaC" className="p2a-tbtn p2a-tbtn-slate">
            <IcoDownload className="h-3.5 w-3.5 shrink-0" style={{ transform: "rotate(180deg)" }} />
            <span>Import</span>
          </button>

          <ExportMenu
            disabled={!activeDocId || busy}
            open={activeMenu === "export"}
            pageCount={pageCount}
            onToggle={() => toggleMenu("export")}
            onClose={closeMenus}
            onExport={exportActions.onExport}
            onExportBundle={exportActions.onExportBundle}
            onCopyExport={exportActions.onCopyExport}
            onOpenArchitectureSpec={exportActions.onOpenArchitectureSpec}
          />
        </div>

        <button
          type="button"
          data-testid="header-ai-models-btn"
          aria-label="Configure AI Models & API Keys"
          title="Manage AI API Keys & Models"
          onClick={() => {
            closeMenus();
            navActions.onOpenAiModels();
          }}
          className="p2a-tbtn p2a-bg-aws font-semibold hover:opacity-90"
        >
          <IcoLock className="h-3.5 w-3.5 shrink-0" />
          <span>API Keys</span>
          {customModelCount > 0 ? (
            <span className="rounded-full bg-slate-950/25 px-1.5 font-mono text-[10px] leading-4 font-bold">
              {customModelCount}
            </span>
          ) : null}
        </button>
      </div>
    </header>
  );
};

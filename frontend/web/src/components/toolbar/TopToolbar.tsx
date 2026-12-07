import React, { useCallback, useRef, useState } from "react";
import {
  Activity,
  ChevronDown,
  Cloud,
  Code2,
  DollarSign,
  FileUp,
  GitCompareArrows,
  Inbox,
  Layers,
  Radar,
  Redo2,
  ShieldCheck,
  Sparkles,
  Undo2,
  Wrench
} from "lucide-react";

import type {
  DocumentSummary,
  ExportBundleFormat,
  ExportFormat,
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
  onExport: (format: ExportFormat, scale?: number) => void;
  onExportBundle?: (format: ExportBundleFormat, scale?: number) => void;
  onOpenVersions: () => void;
  onToggleAiDrawer: () => void;
  onOpenShortcuts?: () => void;
  mcpPendingCount?: number;
  onOpenMcpInbox?: () => void;
}

const TOOL_TABS: Array<{
  id: Exclude<WorkbenchTab, "canvas">;
  label: string;
  desc: string;
  icon: React.ReactNode;
}> = [
  {
    id: "findings",
    label: "Findings",
    desc: "Well-Architected & security/cost guardrails",
    icon: <ShieldCheck className="h-3.5 w-3.5 shrink-0" />
  },
  {
    id: "drift",
    label: "Drift",
    desc: "Compare Terraform / CloudFormation drift",
    icon: <GitCompareArrows className="h-3.5 w-3.5 shrink-0" />
  },
  {
    id: "terraform",
    label: "Terraform",
    desc: "Generate & inspect offline HCL baseline",
    icon: <Code2 className="h-3.5 w-3.5 shrink-0" />
  },
  {
    id: "pricing",
    label: "Pricing",
    desc: "Offline monthly AWS cost estimate",
    icon: <DollarSign className="h-3.5 w-3.5 shrink-0" />
  },
  {
    id: "simulation",
    label: "Simulation",
    desc: "Bounded request flow & bottleneck analysis",
    icon: <Activity className="h-3.5 w-3.5 shrink-0" />
  },
  {
    id: "discovery",
    label: "Discovery",
    desc: "Read-only AWS / MiniStack resource preview",
    icon: <Radar className="h-3.5 w-3.5 shrink-0" />
  }
];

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
  onOpenMcpInbox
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

  const activeTool = TOOL_TABS.find((t) => t.id === activeTab) ?? null;

  return (
    <header
      ref={headerRef}
      className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-slate-700/60 bg-[#232F3E] px-3 text-white shadow-xs"
    >
      <div className="flex min-w-0 items-center gap-2">
        <div className="flex shrink-0 items-center gap-1.5 pr-1">
          <Cloud className="h-5 w-5 shrink-0 text-[#FF9900]" />
          <span className="whitespace-nowrap text-sm font-bold tracking-tight">prompt2aws</span>
        </div>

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
            className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-emerald-600 px-2.5 text-xs font-medium text-white hover:bg-emerald-500 disabled:opacity-50"
          >
            Save Copy
          </button>
        ) : null}

        <div className="flex shrink-0 items-center rounded bg-slate-800 p-0.5">
          <button
            type="button"
            disabled={!canUndo || busy}
            onClick={onUndo}
            title="Undo (Ctrl+Z)"
            aria-label="Undo"
            className="rounded p-1 text-slate-200 hover:bg-slate-700 disabled:opacity-35"
          >
            <Undo2 className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            disabled={!canRedo || busy}
            onClick={onRedo}
            title="Redo (Ctrl+Shift+Z)"
            aria-label="Redo"
            className="rounded p-1 text-slate-200 hover:bg-slate-700 disabled:opacity-35"
          >
            <Redo2 className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      <nav
        aria-label="Workbench views"
        className="flex shrink-0 items-center gap-1 rounded-lg bg-slate-800/90 p-0.5"
      >
        <button
          type="button"
          onClick={() => {
            closeMenus();
            onTabChange("canvas");
          }}
          className={`inline-flex h-7 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium transition ${
            activeTab === "canvas"
              ? "bg-[#FF9900] text-slate-950 shadow-xs"
              : "text-slate-300 hover:bg-slate-700 hover:text-white"
          }`}
        >
          <Layers className="h-3.5 w-3.5 shrink-0" />
          Canvas
        </button>

        <div className="relative shrink-0">
          <button
            type="button"
            aria-haspopup="menu"
            aria-expanded={openMenu === "tools"}
            data-testid="workbench-tools-trigger"
            onClick={() => toggleMenu("tools")}
            className={`inline-flex h-7 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium transition ${
              activeTool
                ? "bg-[#FF9900] text-slate-950 shadow-xs"
                : "text-slate-300 hover:bg-slate-700 hover:text-white"
            }`}
          >
            {activeTool ? activeTool.icon : <Wrench className="h-3.5 w-3.5 shrink-0" />}
            <span>{activeTool ? activeTool.label : "Tools"}</span>
            <ChevronDown className="h-3 w-3 shrink-0" />
          </button>
          {openMenu === "tools" ? (
            <div
              role="menu"
              className="p2a-panel absolute left-0 z-50 mt-1 w-64 rounded-lg border py-1 shadow-lg"
            >
              <div className="px-3 pt-1 pb-0.5 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]">
                Analysis &amp; Cloud Workbench
              </div>
              {TOOL_TABS.map((t) => (
                <button
                  key={t.id}
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    closeMenus();
                    onTabChange(t.id);
                  }}
                  className={`flex w-full items-start gap-2.5 px-3 py-1.5 text-left text-xs transition ${
                    activeTab === t.id
                      ? "bg-[var(--p2a-accent-bg)] text-[var(--p2a-accent-text)]"
                      : "text-[var(--p2a-text)] hover:bg-[var(--p2a-surface-hover)]"
                  }`}
                >
                  <span className="mt-0.5 text-[var(--p2a-text-secondary)]">{t.icon}</span>
                  <span className="flex flex-col">
                    <span className="font-semibold">{t.label}</span>
                    <span className="text-[10px] text-[var(--p2a-text-muted)]">{t.desc}</span>
                  </span>
                </button>
              ))}
            </div>
          ) : null}
        </div>
      </nav>

      <div className="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          disabled={busy}
          onClick={onTriggerImport}
          title="Import .p2a.yaml, .p2a.json, .drawio, Terraform (.tf/.tf.json), or CloudFormation"
          className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-slate-700 px-2.5 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-50"
        >
          <FileUp className="h-3.5 w-3.5 shrink-0" />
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
            className={`inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded px-2 text-xs font-medium transition ${
              mcpPendingCount > 0
                ? "bg-amber-500/20 text-amber-300 ring-1 ring-amber-400/50 hover:bg-amber-500/30"
                : "bg-slate-700 text-slate-200 hover:bg-slate-600"
            }`}
          >
            <Inbox className="h-3.5 w-3.5 shrink-0" />
            <span>MCP</span>
            {mcpPendingCount > 0 ? (
              <span className="rounded-full bg-amber-400 px-1.5 text-[10px] font-bold text-slate-950">
                {mcpPendingCount}
              </span>
            ) : null}
          </button>
        ) : null}

        <button
          type="button"
          onClick={onOpenAiGenerate}
          className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-[#FF9900] px-2.5 text-xs font-semibold text-slate-950 hover:bg-amber-400"
        >
          <Sparkles className="h-3.5 w-3.5 shrink-0" />
          <span>AI</span>
        </button>

        <span
          title={`Network: ${networkState} | Catalog: ${catalogMode}`}
          className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded-full bg-emerald-500/20 px-2.5 text-[11px] font-medium text-emerald-300"
        >
          {networkState}
        </span>
      </div>
    </header>
  );
};

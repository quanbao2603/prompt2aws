import React, { useEffect, useRef, useState } from "react";
import {
  Activity,
  Check,
  ChevronDown,
  Cloud,
  Code2,
  DollarSign,
  Download,
  FilePlus2,
  FileUp,
  FolderKanban,
  GitCompareArrows,
  History,
  KeyRound,
  Layers,
  Monitor,
  Moon,
  Pencil,
  Radar,
  Redo2,
  Settings2,
  ShieldCheck,
  Sparkles,
  Sun,
  Undo2,
  Wrench,
  X
} from "lucide-react";

import type {
  DocumentSummary,
  ExportFormat,
  NetworkState,
  SampleId,
  ThemePreset,
  WorkbenchTab
} from "../api/types";

interface TopToolbarProps {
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
  onSelectDocument: (id: string) => void;
  onRenameDocument?: (id: string, title: string) => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
  onSaveCopy?: () => void;
  onTriggerImport: () => void;
  onOpenAiGenerate: () => void;
  onUndo: () => void;
  onRedo: () => void;
  onThemeChange: (theme: ThemePreset) => void;
  onTabChange: (tab: WorkbenchTab) => void;
  onExport: (format: ExportFormat, scale?: number) => void;
  onOpenVersions: () => void;
  onToggleAiDrawer: () => void;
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
  onSelectDocument,
  onRenameDocument,
  onCreateSample,
  onSaveCopy,
  onTriggerImport,
  onOpenAiGenerate,
  onUndo,
  onRedo,
  onThemeChange,
  onTabChange,
  onExport,
  onOpenVersions,
  onToggleAiDrawer
}) => {
  const [openMenu, setOpenMenu] = useState<OpenMenu>(null);
  const [newCanvasName, setNewCanvasName] = useState("");
  const [editingDocId, setEditingDocId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState("");
  const headerRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!openMenu) {
      setEditingDocId(null);
      return;
    }
    const onPointerDown = (e: MouseEvent) => {
      if (headerRef.current && !headerRef.current.contains(e.target as Node)) {
        setOpenMenu(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (editingDocId) {
          setEditingDocId(null);
        } else {
          setOpenMenu(null);
        }
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [openMenu, editingDocId]);

  const toggleMenu = (menu: Exclude<OpenMenu, null>) => {
    setOpenMenu((prev) => (prev === menu ? null : menu));
  };

  const activeTool = TOOL_TABS.find((t) => t.id === activeTab) ?? null;
  const activeProjectDoc = documents.find((doc) => doc.id === activeDocId) ?? null;
  const activeProjectLabel = isExampleDoc
    ? `Example: ${activeDocTitle || activeDocId}`
    : activeProjectDoc
      ? `${activeProjectDoc.title} (r${activeProjectDoc.document_revision})`
      : activeDocTitle
        ? `${activeDocTitle} (r${revision})`
        : "My Canvases (0)";

  const submitNewBlankCanvas = (e: React.FormEvent) => {
    e.preventDefault();
    const title = newCanvasName.trim();
    setNewCanvasName("");
    setOpenMenu(null);
    onCreateSample("blank", title || undefined);
  };

  return (
    <header
      ref={headerRef}
      className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-slate-200 bg-[#232F3E] px-3 text-white shadow-xs"
    >
      {/* Left: Brand + My Canvases switcher (with New Canvas) + Sample + Save Copy + Undo/Redo */}
      <div className="flex min-w-0 items-center gap-2">
        <div className="flex shrink-0 items-center gap-1.5 pr-1">
          <Cloud className="h-5 w-5 shrink-0 text-[#FF9900]" />
          <span className="whitespace-nowrap text-sm font-bold tracking-tight">prompt2aws</span>
        </div>

        {/* My Canvases dropdown + inline Create New Canvas */}
        <div className="relative min-w-0 shrink">
          <button
            type="button"
            aria-label="Active architecture document"
            aria-haspopup="menu"
            aria-expanded={openMenu === "projects"}
            disabled={busy}
            onClick={() => toggleMenu("projects")}
            className="inline-flex h-7 min-w-[130px] max-w-[215px] items-center justify-between gap-1.5 rounded border border-slate-600 bg-slate-800 px-2 text-xs text-white hover:border-slate-500 hover:bg-slate-700/80 focus:border-[#FF9900] focus:outline-none disabled:opacity-50"
          >
            <span className="flex min-w-0 items-center gap-1.5">
              <FolderKanban className="h-3.5 w-3.5 shrink-0 text-[#FF9900]" />
              <span className="truncate font-medium">{activeProjectLabel}</span>
            </span>
            <ChevronDown className="h-3 w-3 shrink-0 text-slate-300" />
          </button>

          {openMenu === "projects" ? (
            <div className="absolute left-0 z-50 mt-1 w-76 rounded-lg border border-slate-200 bg-white py-1.5 text-slate-800 shadow-xl">
              <div className="flex items-center justify-between px-3 pt-0.5 pb-1">
                <span className="text-[10px] font-bold uppercase tracking-wider text-slate-500">
                  My Canvases
                </span>
                <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-slate-600">
                  {documents.length}
                </span>
              </div>

              <div className="max-h-52 overflow-y-auto px-1">
                {documents.length === 0 ? (
                  <p className="px-2 py-2 text-[11px] text-slate-400">
                    No personal canvases yet. Create one below.
                  </p>
                ) : (
                  documents.map((doc) => {
                    const isActive = !isExampleDoc && doc.id === activeDocId;
                    const isEditing = editingDocId === doc.id;
                    if (isEditing) {
                      return (
                        <form
                          key={doc.id}
                          onSubmit={(e) => {
                            e.preventDefault();
                            const trimmed = editingTitle.trim();
                            setEditingDocId(null);
                            if (trimmed && trimmed !== doc.title.trim()) {
                              onRenameDocument?.(doc.id, trimmed);
                            }
                          }}
                          className="flex items-center gap-1 rounded-md bg-slate-100 px-1.5 py-1"
                        >
                          <input
                            type="text"
                            autoFocus
                            value={editingTitle}
                            onChange={(e) => setEditingTitle(e.target.value)}
                            aria-label="Rename canvas"
                            className="h-6 min-w-0 flex-1 rounded border border-amber-400 bg-white px-1.5 text-xs text-slate-900 focus:border-[#FF9900] focus:outline-none"
                          />
                          <button
                            type="submit"
                            aria-label="Save canvas name"
                            title="Save name"
                            disabled={busy || !editingTitle.trim()}
                            className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded bg-emerald-600 text-white hover:bg-emerald-500 disabled:opacity-40"
                          >
                            <Check className="h-3.5 w-3.5" />
                          </button>
                          <button
                            type="button"
                            aria-label="Cancel rename"
                            title="Cancel"
                            onClick={() => setEditingDocId(null)}
                            className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-slate-500 hover:bg-slate-200 hover:text-slate-800"
                          >
                            <X className="h-3.5 w-3.5" />
                          </button>
                        </form>
                      );
                    }
                    return (
                      <div
                        key={doc.id}
                        className={`group flex w-full items-center gap-1 rounded-md px-1.5 py-1 text-xs transition-colors ${
                          isActive
                            ? "bg-amber-50 font-semibold text-[#232F3E]"
                            : "text-slate-700 hover:bg-slate-100"
                        }`}
                      >
                        <button
                          type="button"
                          onClick={() => {
                            setOpenMenu(null);
                            onSelectDocument(doc.id);
                          }}
                          className="flex min-w-0 flex-1 items-center justify-between gap-2 py-0.5 text-left"
                        >
                          <span className="flex min-w-0 items-center gap-1.5">
                            <span className="inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center">
                              {isActive ? <Check className="h-3.5 w-3.5 text-[#FF9900]" /> : null}
                            </span>
                            <span className="truncate">{doc.title}</span>
                          </span>
                          <span className="shrink-0 font-mono text-[10px] text-slate-400">
                            r{doc.document_revision}
                          </span>
                        </button>
                        {onRenameDocument ? (
                          <button
                            type="button"
                            aria-label={`Rename ${doc.title}`}
                            title="Rename canvas"
                            disabled={busy}
                            onClick={(e) => {
                              e.stopPropagation();
                              setEditingDocId(doc.id);
                              setEditingTitle(doc.title);
                            }}
                            className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-slate-400 hover:bg-slate-200/80 hover:text-slate-800 disabled:opacity-40"
                          >
                            <Pencil className="h-3 w-3" />
                          </button>
                        ) : null}
                      </div>
                    );
                  })
                )}
              </div>

              {isExampleDoc && onSaveCopy ? (
                <div className="mt-1 border-t border-slate-100 px-2 pt-1.5">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => {
                      setOpenMenu(null);
                      onSaveCopy();
                    }}
                    className="flex w-full items-center justify-center gap-1.5 rounded-md bg-amber-50 px-2.5 py-1.5 text-[11px] font-semibold text-amber-900 hover:bg-amber-100"
                  >
                    <FilePlus2 className="h-3.5 w-3.5" />
                    <span>Save Current Example to My Canvases</span>
                  </button>
                </div>
              ) : null}

              <form
                onSubmit={submitNewBlankCanvas}
                className="mt-1.5 border-t border-slate-200 px-2.5 pt-2 pb-1"
              >
                <label className="mb-1 block text-[10px] font-bold uppercase tracking-wider text-emerald-700">
                  Create New Canvas
                </label>
                <div className="flex items-center gap-1.5">
                  <input
                    type="text"
                    value={newCanvasName}
                    onChange={(e) => setNewCanvasName(e.target.value)}
                    placeholder="Canvas name (optional)..."
                    aria-label="New canvas name"
                    className="h-7 min-w-0 flex-1 rounded border border-slate-300 bg-white px-2 text-xs text-slate-900 placeholder:text-slate-400 focus:border-emerald-600 focus:outline-none"
                  />
                  <button
                    type="submit"
                    disabled={busy}
                    className="inline-flex h-7 shrink-0 items-center gap-1 rounded bg-emerald-600 px-2.5 text-xs font-semibold text-white hover:bg-emerald-500 disabled:opacity-50"
                  >
                    <FilePlus2 className="h-3.5 w-3.5" />
                    <span>New</span>
                  </button>
                </div>
              </form>
            </div>
          ) : null}
        </div>

        {/* Sample / New Project dropdown */}
        <div className="relative shrink-0">
          <button
            type="button"
            disabled={busy}
            onClick={() => toggleMenu("sample")}
            className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-slate-700 px-2.5 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-50"
          >
            <span>+ Sample</span>
            <ChevronDown className="h-3 w-3 shrink-0" />
          </button>
          {openMenu === "sample" ? (
            <div className="absolute left-0 z-50 mt-1 w-72 rounded-lg border border-slate-200 bg-white py-1 text-slate-800 shadow-lg">
              <div className="px-3 pt-1 pb-0.5 text-[10px] font-bold uppercase tracking-wider text-emerald-700">
                My Project (Saved on Reload)
              </div>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onCreateSample("blank");
                }}
                className="flex w-full flex-col px-3 py-1.5 text-left text-xs hover:bg-emerald-50"
              >
                <span className="font-semibold text-emerald-900">+ New Blank Canvas</span>
                <span className="text-[10px] text-slate-500">
                  Empty AWS Cloud workspace — persists all edits across reload
                </span>
              </button>
              <div className="my-1 border-t border-slate-100" />
              <div className="px-3 pt-0.5 pb-0.5 text-[10px] font-bold uppercase tracking-wider text-amber-700">
                AWS Examples (Auto-reset on Reload)
              </div>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onCreateSample("aws_workload_discovery");
                }}
                className="flex w-full flex-col px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                <span className="font-semibold">AWS Workload (VPC + ALB + ECS + RDS)</span>
                <span className="text-[10px] text-slate-500">Multi-tier production discovery sample</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onCreateSample("ha_three_tier");
                }}
                className="flex w-full flex-col px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                <span className="font-semibold">3-Tier HA Web App (ALB + ECS + RDS)</span>
                <span className="text-[10px] text-slate-500">
                  CloudFront + WAF + ALB + Fargate + Multi-AZ RDS + Redis
                </span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onCreateSample("event_driven_eda");
                }}
                className="flex w-full flex-col px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                <span className="font-semibold">Event-Driven Microservices</span>
                <span className="text-[10px] text-slate-500">
                  API GW + EventBridge + SQS + SNS + Lambda + DynamoDB
                </span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onCreateSample("logical_architecture");
                }}
                className="flex w-full flex-col px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                <span className="font-semibold">Serverless Logical Architecture</span>
                <span className="text-[10px] text-slate-500">CloudFront + API GW + Lambda + DynamoDB</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onCreateSample("shorthand_single_page");
                }}
                className="flex w-full flex-col px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                <span className="font-semibold">Minimal Single-Page Starter</span>
                <span className="text-[10px] text-slate-500">Compact starter for quick prototyping</span>
              </button>
            </div>
          ) : null}
        </div>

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

      {/* Center: Compact Canvas + Tools Dropdown (eliminates 7-tab crowding) */}
      <nav aria-label="Workbench views" className="flex shrink-0 items-center gap-1 rounded-lg bg-slate-800/90 p-0.5">
        <button
          type="button"
          onClick={() => {
            setOpenMenu(null);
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
              className="absolute left-0 z-50 mt-1 w-64 rounded-lg border border-slate-200 bg-white py-1 text-slate-800 shadow-lg"
            >
              <div className="px-3 pt-1 pb-0.5 text-[10px] font-bold uppercase tracking-wider text-slate-400">
                Analysis &amp; Cloud Workbench
              </div>
              {TOOL_TABS.map((t) => (
                <button
                  key={t.id}
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setOpenMenu(null);
                    onTabChange(t.id);
                  }}
                  className={`flex w-full items-start gap-2.5 px-3 py-1.5 text-left text-xs transition ${
                    activeTab === t.id ? "bg-amber-50 text-amber-950" : "hover:bg-slate-50"
                  }`}
                >
                  <span className="mt-0.5 text-slate-600">{t.icon}</span>
                  <span className="flex flex-col">
                    <span className="font-semibold">{t.label}</span>
                    <span className="text-[10px] text-slate-500">{t.desc}</span>
                  </span>
                </button>
              ))}
            </div>
          ) : null}
        </div>
      </nav>

      {/* Right: Import/Export + AI + Settings (Theme, Versions, BYOK) + Status */}
      <div className="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          disabled={busy}
          onClick={onTriggerImport}
          title="Import .p2a.yaml, .p2a.json, or .drawio file"
          className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-slate-700 px-2.5 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-50"
        >
          <FileUp className="h-3.5 w-3.5 shrink-0" />
          <span>Import</span>
        </button>

        {/* Export dropdown */}
        <div className="relative shrink-0">
          <button
            type="button"
            disabled={!activeDocId || busy}
            onClick={() => toggleMenu("export")}
            className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-slate-700 px-2.5 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-40"
          >
            <Download className="h-3.5 w-3.5 shrink-0" />
            <span>Export</span>
            <ChevronDown className="h-3 w-3 shrink-0" />
          </button>
          {openMenu === "export" ? (
            <div className="absolute right-0 z-50 mt-1 w-48 rounded-lg border border-slate-200 bg-white py-1 text-slate-800 shadow-lg">
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onExport("svg");
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download SVG
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onExport("png", 1.0);
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download PNG (1x)
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onExport("png", 2.0);
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download PNG (2x HD)
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onExport("drawio");
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download Draw.io (.drawio)
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onExport("mermaid");
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download Mermaid (.mmd)
              </button>
            </div>
          ) : null}
        </div>

        {/* Settings dropdown: Theme, Version History, BYOK Drawer */}
        <div className="relative shrink-0">
          <button
            type="button"
            aria-label="Workspace settings, theme and history"
            title="Theme, Version History & BYOK Settings"
            onClick={() => toggleMenu("settings")}
            className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-slate-700 px-2 text-xs font-medium text-slate-100 hover:bg-slate-600"
          >
            <Settings2 className="h-3.5 w-3.5 shrink-0" />
            <span className="hidden md:inline">r{revision}</span>
            <ChevronDown className="h-3 w-3 shrink-0" />
          </button>
          {openMenu === "settings" ? (
            <div className="absolute right-0 z-50 mt-1 w-60 rounded-lg border border-slate-200 bg-white py-1.5 text-slate-800 shadow-lg">
              <div className="px-3 pb-1 text-[10px] font-bold uppercase tracking-wider text-slate-400">
                Appearance
              </div>
              <div
                role="radiogroup"
                aria-label="Canvas theme"
                className="mx-2 mb-1.5 grid grid-cols-3 gap-1 rounded-lg bg-slate-100 p-1"
              >
                {(
                  [
                    { id: "light", label: "Light", icon: <Sun className="h-3.5 w-3.5" /> },
                    { id: "dark", label: "Dark", icon: <Moon className="h-3.5 w-3.5" /> },
                    { id: "system", label: "System", icon: <Monitor className="h-3.5 w-3.5" /> }
                  ] as const
                ).map((opt) => (
                  <button
                    key={opt.id}
                    type="button"
                    role="radio"
                    aria-checked={theme === opt.id}
                    onClick={() => onThemeChange(opt.id)}
                    className={`flex flex-col items-center justify-center gap-0.5 rounded-md py-1.5 text-[11px] font-medium transition ${
                      theme === opt.id
                        ? "bg-[#232F3E] text-white shadow-xs"
                        : "text-slate-600 hover:bg-white hover:text-slate-900"
                    }`}
                  >
                    {opt.icon}
                    <span>{opt.label}</span>
                  </button>
                ))}
              </div>
              <div className="my-1 border-t border-slate-100" />
              <button
                type="button"
                disabled={!activeDocId}
                onClick={() => {
                  setOpenMenu(null);
                  onOpenVersions();
                }}
                className="flex w-full items-center justify-between px-3 py-1.5 text-left text-xs hover:bg-amber-50 disabled:opacity-40"
              >
                <span className="inline-flex items-center gap-2 font-medium">
                  <History className="h-3.5 w-3.5 text-slate-500" />
                  Version History
                </span>
                <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] font-semibold text-slate-600">
                  r{revision}
                </span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onToggleAiDrawer();
                }}
                className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-xs font-medium hover:bg-amber-50"
              >
                <KeyRound className="h-3.5 w-3.5 text-slate-500" />
                Toggle AI / BYOK Panel
              </button>
            </div>
          ) : null}
        </div>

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

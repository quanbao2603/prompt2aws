import React, { useState } from "react";
import {
  Activity,
  ChevronDown,
  Cloud,
  Code2,
  DollarSign,
  Download,
  FileUp,
  GitCompareArrows,
  History,
  KeyRound,
  Layers,
  Radar,
  Redo2,
  ShieldCheck,
  Sparkles,
  Undo2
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
  revision: number;
  networkState: NetworkState;
  catalogMode: string;
  theme: ThemePreset;
  activeTab: WorkbenchTab;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  onSelectDocument: (id: string) => void;
  onCreateSample: (sampleId: SampleId) => void;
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

const WORKBENCH_TABS: Array<{ id: WorkbenchTab; label: string; icon: React.ReactNode }> = [
  { id: "canvas", label: "Canvas", icon: <Layers className="h-3.5 w-3.5" /> },
  { id: "findings", label: "Findings", icon: <ShieldCheck className="h-3.5 w-3.5" /> },
  { id: "drift", label: "Drift", icon: <GitCompareArrows className="h-3.5 w-3.5" /> },
  { id: "terraform", label: "Terraform", icon: <Code2 className="h-3.5 w-3.5" /> },
  { id: "pricing", label: "Pricing", icon: <DollarSign className="h-3.5 w-3.5" /> },
  { id: "simulation", label: "Simulation", icon: <Activity className="h-3.5 w-3.5" /> },
  { id: "discovery", label: "Discovery", icon: <Radar className="h-3.5 w-3.5" /> }
];

export const TopToolbar: React.FC<TopToolbarProps> = ({
  documents,
  activeDocId,
  revision,
  networkState,
  catalogMode,
  theme,
  activeTab,
  canUndo,
  canRedo,
  busy,
  onSelectDocument,
  onCreateSample,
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
  const [sampleOpen, setSampleOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);

  return (
    <header className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-slate-200 bg-[#232F3E] px-3 text-white shadow-xs">
      {/* Left: Brand + Document switcher + Sample/Import */}
      <div className="flex min-w-0 items-center gap-2">
        <div className="flex items-center gap-1.5 pr-1">
          <Cloud className="h-5 w-5 text-[#FF9900]" />
          <span className="text-sm font-bold tracking-tight">prompt2aws</span>
        </div>

        <select
          aria-label="Active architecture document"
          value={activeDocId}
          onChange={(e) => onSelectDocument(e.target.value)}
          className="h-7 max-w-[180px] rounded border border-slate-600 bg-slate-800 px-2 text-xs text-white focus:border-[#FF9900] focus:outline-none"
        >
          {documents.length === 0 ? (
            <option value="">No document</option>
          ) : (
            documents.map((doc) => (
              <option key={doc.id} value={doc.id}>
                {doc.title} (r{doc.document_revision})
              </option>
            ))
          )}
        </select>

        {/* Sample dropdown */}
        <div className="relative">
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              setSampleOpen((v) => !v);
              setExportOpen(false);
            }}
            className="inline-flex h-7 items-center gap-1 rounded bg-slate-700 px-2 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-50"
          >
            + Sample <ChevronDown className="h-3 w-3" />
          </button>
          {sampleOpen ? (
            <div className="absolute left-0 z-50 mt-1 w-60 rounded-lg border border-slate-200 bg-white py-1 text-slate-800 shadow-lg">
              <button
                type="button"
                onClick={() => {
                  setSampleOpen(false);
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
                  setSampleOpen(false);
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
                  setSampleOpen(false);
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

        <button
          type="button"
          disabled={busy}
          onClick={onTriggerImport}
          title="Import .p2a.yaml, .p2a.json, or .drawio file"
          className="inline-flex h-7 items-center gap-1 rounded bg-slate-700 px-2 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-50"
        >
          <FileUp className="h-3.5 w-3.5" /> Import
        </button>

        <div className="flex items-center rounded bg-slate-800 p-0.5">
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

      {/* Center: Workbench Tabs */}
      <nav aria-label="Workbench views" className="hidden items-center gap-1 rounded-lg bg-slate-800/90 p-0.5 lg:flex">
        {WORKBENCH_TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            onClick={() => onTabChange(t.id)}
            className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 text-xs font-medium transition ${
              activeTab === t.id
                ? "bg-[#FF9900] text-slate-950 shadow-xs"
                : "text-slate-300 hover:bg-slate-700 hover:text-white"
            }`}
          >
            {t.icon}
            {t.label}
          </button>
        ))}
      </nav>

      {/* Right: Theme + Export + Versions + AI/BYOK + Status */}
      <div className="flex items-center gap-1.5">
        <select
          aria-label="Canvas theme"
          value={theme}
          onChange={(e) => onThemeChange(e.target.value as ThemePreset)}
          className="hidden h-7 rounded border border-slate-600 bg-slate-800 px-1.5 text-[11px] text-slate-200 xl:block"
        >
          <option value="aws_official">AWS Official</option>
          <option value="minimal_bw">Minimal B&amp;W</option>
          <option value="dark">Dark</option>
        </select>

        {/* Export dropdown */}
        <div className="relative">
          <button
            type="button"
            disabled={!activeDocId || busy}
            onClick={() => {
              setExportOpen((v) => !v);
              setSampleOpen(false);
            }}
            className="inline-flex h-7 items-center gap-1 rounded bg-slate-700 px-2 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-40"
          >
            <Download className="h-3.5 w-3.5" /> Export <ChevronDown className="h-3 w-3" />
          </button>
          {exportOpen ? (
            <div className="absolute right-0 z-50 mt-1 w-44 rounded-lg border border-slate-200 bg-white py-1 text-slate-800 shadow-lg">
              <button
                type="button"
                onClick={() => {
                  setExportOpen(false);
                  onExport("svg");
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download SVG
              </button>
              <button
                type="button"
                onClick={() => {
                  setExportOpen(false);
                  onExport("png", 1.0);
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download PNG (1x)
              </button>
              <button
                type="button"
                onClick={() => {
                  setExportOpen(false);
                  onExport("png", 2.0);
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download PNG (2x HD)
              </button>
              <button
                type="button"
                onClick={() => {
                  setExportOpen(false);
                  onExport("drawio");
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download Draw.io (.drawio)
              </button>
              <button
                type="button"
                onClick={() => {
                  setExportOpen(false);
                  onExport("mermaid");
                }}
                className="block w-full px-3 py-1.5 text-left text-xs hover:bg-amber-50"
              >
                Download Mermaid (.mmd)
              </button>
            </div>
          ) : null}
        </div>

        <button
          type="button"
          disabled={!activeDocId}
          onClick={onOpenVersions}
          title="Version History"
          className="inline-flex h-7 items-center gap-1 rounded bg-slate-700 px-2 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-40"
        >
          <History className="h-3.5 w-3.5" />
          <span className="hidden sm:inline">r{revision}</span>
        </button>

        <button
          type="button"
          onClick={onOpenAiGenerate}
          className="inline-flex h-7 items-center gap-1 rounded bg-[#FF9900] px-2.5 text-xs font-semibold text-slate-950 hover:bg-amber-400"
        >
          <Sparkles className="h-3.5 w-3.5" /> AI
        </button>

        <button
          type="button"
          onClick={onToggleAiDrawer}
          title="AI Assistant & RAM-only BYOK settings"
          className="inline-flex h-7 items-center rounded bg-slate-700 px-1.5 text-xs text-slate-200 hover:bg-slate-600"
        >
          <KeyRound className="h-3.5 w-3.5" />
        </button>

        <span
          title={`Network: ${networkState} | Catalog: ${catalogMode}`}
          className="hidden rounded-full bg-emerald-500/20 px-2 py-0.5 text-[10px] font-medium text-emerald-300 xl:inline-block"
        >
          {networkState}
        </span>
      </div>
    </header>
  );
};

import React from "react";
import { FileUp, Layers, Sparkles } from "lucide-react";

interface WelcomeEmptyStateProps {
  onLoadSample: () => void;
  onImportFile: () => void;
  onOpenAiGenerate: () => void;
}

export const WelcomeEmptyState: React.FC<WelcomeEmptyStateProps> = ({
  onLoadSample,
  onImportFile,
  onOpenAiGenerate
}) => (
  <div
    data-testid="welcome-empty-state"
    className="flex h-full w-full flex-col items-center justify-center bg-[var(--p2a-canvas-bg)] p-8 text-[var(--p2a-text)]"
  >
    <div className="max-w-2xl text-center">
      <div className="mx-auto mb-4 inline-flex h-12 w-12 items-center justify-center rounded-xl bg-[#232F3E] text-[#FF9900] shadow-md">
        <Layers className="h-6 w-6" />
      </div>
      <h2 className="text-2xl font-bold tracking-tight">
        prompt2aws Local Architecture Workbench
      </h2>
      <p className="mt-2 text-sm text-[var(--p2a-text-secondary)]">
        Local-first AWS diagramming, Rust deterministic auto-layout, Terraform HCL baseline,
        offline cost estimation, and bounded simulation — zero cloud credentials required to start.
      </p>

      <div className="mt-8 grid grid-cols-1 gap-4 sm:grid-cols-3">
        <button
          type="button"
          onClick={onLoadSample}
          className="p2a-card group flex flex-col items-center rounded-xl border p-5 text-center shadow-xs transition hover:border-[#FF9900] hover:shadow-md"
        >
          <span className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-lg bg-amber-100 text-amber-700 group-hover:bg-[#FF9900] group-hover:text-white">
            <Layers className="h-5 w-5" />
          </span>
          <span className="text-sm font-semibold">Load AWS Sample</span>
          <span className="mt-1 text-xs text-[var(--p2a-text-muted)]">
            Open VPC + ALB + ECS + RDS golden fixture
          </span>
        </button>

        <button
          type="button"
          onClick={onImportFile}
          className="p2a-card group flex flex-col items-center rounded-xl border p-5 text-center shadow-xs transition hover:border-emerald-500 hover:shadow-md"
        >
          <span className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-lg bg-emerald-100 text-emerald-700 group-hover:bg-emerald-600 group-hover:text-white">
            <FileUp className="h-5 w-5" />
          </span>
          <span className="text-sm font-semibold">Import .p2a.yaml / .drawio</span>
          <span className="mt-1 text-xs text-[var(--p2a-text-muted)]">
            Validate and import local architecture files
          </span>
        </button>

        <button
          type="button"
          onClick={onOpenAiGenerate}
          className="p2a-card group flex flex-col items-center rounded-xl border p-5 text-center shadow-xs transition hover:border-indigo-500 hover:shadow-md"
        >
          <span className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-lg bg-indigo-100 text-indigo-700 group-hover:bg-indigo-600 group-hover:text-white">
            <Sparkles className="h-5 w-5" />
          </span>
          <span className="text-sm font-semibold">Generate with AI</span>
          <span className="mt-1 text-xs text-[var(--p2a-text-muted)]">
            Describe AWS workload — preview &amp; approve diff
          </span>
        </button>
      </div>
    </div>
  </div>
);

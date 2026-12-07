import React from "react";

import { IcoDownload, IcoLayers, IcoSparkles } from "../SvgIcon";

interface WelcomeEmptyStateProps {
  onLoadSample: () => void;
  onImportFile: () => void;
  onOpenAiGenerate: () => void;
}

export const WelcomeEmptyState: React.FC<WelcomeEmptyStateProps> = ({
  onLoadSample,
  onImportFile,
  onOpenAiGenerate
}) => {
  const cards = [
    ["Load AWS Sample", "Open VPC + ALB + ECS + RDS golden fixture", "p2a-hb-aws", "bg-amber-100 text-amber-700 group-hover:bg-amber-500", IcoLayers, "", onLoadSample],
    ["Import .p2a.yaml / .drawio", "Validate and import local architecture files", "hover:border-emerald-500", "bg-emerald-100 text-emerald-700 group-hover:bg-emerald-600", IcoDownload, "rotate-180", onImportFile],
    ["Generate with AI", "Describe AWS workload — preview & approve diff", "hover:border-indigo-500", "bg-indigo-100 text-indigo-700 group-hover:bg-indigo-600", IcoSparkles, "", onOpenAiGenerate]
  ] as const;

  return (
    <div
      data-testid="welcome-empty-state"
      className="flex h-full w-full flex-col items-center justify-center p2a-bg-c p-8 p2a-txt"
    >
      <div className="max-w-2xl text-center">
        <div className="p2a-sh mx-auto mb-4 inline-flex h-12 w-12 items-center justify-center rounded-xl p2a-navy p2a-aws">
          <IcoLayers className="h-6 w-6" />
        </div>
        <h2 className="text-2xl font-bold tracking-tight">prompt2aws Local Architecture Workbench</h2>
        <p className="mt-2 text-sm p2a-sub">
          Local-first AWS diagramming, Rust deterministic auto-layout, Terraform HCL baseline,
          offline cost estimation, and bounded simulation — zero cloud credentials required to start.
        </p>

        <div className="mt-8 grid grid-cols-1 gap-4 sm:grid-cols-3">
          {cards.map(([title, desc, hoverCls, iconBg, Icon, iconCls, onClick]) => (
            <button
              key={title}
              type="button"
              onClick={onClick}
              className={`p2a-card p2a-tr p2a-hsh group flex flex-col items-center rounded-xl border p-5 text-center ${hoverCls}`}
            >
              <span className={`mb-3 inline-flex h-10 w-10 items-center justify-center rounded-lg group-hover:text-white ${iconBg}`}>
                <Icon className={`h-5 w-5 ${iconCls}`} />
              </span>
              <span className="text-sm font-semibold">{title}</span>
              <span className="mt-1 text-xs p2a-muted">{desc}</span>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
};

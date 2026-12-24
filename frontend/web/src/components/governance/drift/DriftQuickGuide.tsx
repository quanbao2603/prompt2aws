import React from "react";

export interface DriftQuickGuideProps {
  loading: boolean;
  onRunSampleTerraform: () => void;
  onRunMockCloud: () => void;
}

export const DriftQuickGuide: React.FC<DriftQuickGuideProps> = ({
  loading,
  onRunSampleTerraform,
  onRunMockCloud
}) => {
  return (
    <div className="flex h-full flex-col justify-center gap-3 p-2">
      <div className="rounded border p2a-bdr p2a-bg-s p-4">
        <h3 className="text-sm font-bold p2a-txt">Quick Start: 3 Steps to Sync Architecture Drift</h3>
        <p className="mt-1 p2a-sm p2a-muted">
          Compare your diagram against IaC code or live AWS/MiniStack resources safely — never overwrites without approval.
        </p>
        <ol className="mt-3 flex flex-col gap-2.5 p2a-sm">
          <li className="flex gap-2">
            <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full p2a-bg-aws p2a-xs font-bold text-black">
              1
            </span>
            <div>
              <strong className="p2a-txt">Choose a source (left panel)</strong> — paste/upload IaC code, pick a{" "}
              <em>Workspace File</em>, or connect <em>AWS / MiniStack</em>, then click the orange{" "}
              <strong>Compare</strong> button above.
            </div>
          </li>
          <li className="flex gap-2">
            <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full p2a-bg-aws p2a-xs font-bold text-black">
              2
            </span>
            <div>
              <strong className="p2a-txt">Review &amp; link matches</strong> — inspect <em>In Sync</em>,{" "}
              <em>Drift Items</em>, and protected <em>Stale</em> resources. Use 1-click <strong>Link</strong> when
              diagram nodes and Terraform share the same service under different IDs.
            </div>
          </li>
          <li className="flex gap-2">
            <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full p2a-bg-aws p2a-xs font-bold text-black">
              3
            </span>
            <div>
              <strong className="p2a-txt">Preview &amp; approve sync</strong> — open <em>IaC → Diagram Proposal</em>{" "}
              to preview on Canvas before applying, or <em>Diagram → IaC Proposal</em> to write validated{" "}
              <code className="font-mono">.tf</code> files atomically.
            </div>
          </li>
        </ol>
        <div className="mt-4 flex flex-wrap items-center gap-2 border-t p2a-bdr pt-3">
          <span className="p2a-xs p2a-muted">Try right away:</span>
          <button
            type="button"
            data-testid="drift-quick-try-tf"
            disabled={loading}
            onClick={onRunSampleTerraform}
            className="rounded border p2a-bdr px-2.5 py-1 p2a-xs font-semibold p2a-tinf disabled:opacity-40"
          >
            Run Sample Terraform Compare
          </button>
          <button
            type="button"
            data-testid="drift-quick-try-cloud"
            disabled={loading}
            onClick={onRunMockCloud}
            className="rounded border p2a-bdr px-2.5 py-1 p2a-xs font-semibold p2a-tinf disabled:opacity-40"
          >
            Try Mock AWS Compare
          </button>
        </div>
      </div>
    </div>
  );
};

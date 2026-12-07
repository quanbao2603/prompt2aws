import React from "react";

export const errMsg = (err: unknown): string => (err instanceof Error ? err.message : String(err));

export const MetricCard: React.FC<{ label: string; value: string }> = ({ label, value }) => (
  <div className="p2a-card rounded-xl border p-3.5 shadow-xs">
    <div className="text-[11px] font-medium text-[var(--p2a-text-muted)]">{label}</div>
    <div className="mt-1 font-mono text-lg font-bold text-[var(--p2a-text)]">{value}</div>
  </div>
);

export const EmptyWorkbenchNotice: React.FC<{ title: string }> = ({ title }) => (
  <div className="flex h-full items-center justify-center p-8 text-center text-sm text-[var(--p2a-text-muted)]">
    Load a sample or import a document to inspect <strong>&nbsp;{title}</strong>.
  </div>
);

export const WorkbenchError: React.FC<{ message: string }> = ({ message }) => (
  <div className="p2a-badge-danger m-4 rounded-lg border p-3 text-xs">
    <strong>Error:</strong> {message}
  </div>
);

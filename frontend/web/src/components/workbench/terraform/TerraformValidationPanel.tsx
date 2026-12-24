import React from "react";

import type { HclValidationReport } from "../../../api/types";
import { IcoAlert, IcoCheck } from "../../SvgIcon";

export interface TerraformValidationPanelProps {
  report: HclValidationReport;
  filesValidated: number;
  onJumpToDiagnostic: (file: string, line: number) => void;
  onDismiss: () => void;
}

export const TerraformValidationPanel: React.FC<TerraformValidationPanelProps> = ({
  report,
  filesValidated,
  onJumpToDiagnostic,
  onDismiss
}) => {
  const errors = report.diagnostics.filter((d) => d.severity === "error").length;
  const warnings = report.diagnostics.filter((d) => d.severity === "warning").length;

  return (
    <div
      className={`rounded-lg border p-2.5 p2a-xs ${
        report.valid ? "p2a-badge-success" : "p2a-badge-danger"
      }`}
      data-testid="terraform-validation-panel"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="inline-flex items-center gap-1.5 font-semibold">
          {report.valid ? <IcoCheck className="h-3.5 w-3.5" /> : <IcoAlert className="h-3.5 w-3.5" />}
          Offline HCL Validation: {report.valid ? "Passed" : "Blocking Errors Detected"}
          <span className="font-mono font-normal opacity-85">
            · {filesValidated} files · {report.block_count} blocks · {errors} errors · {warnings} warnings
          </span>
        </span>
        <button
          type="button"
          onClick={onDismiss}
          className="rounded border p2a-bdr px-2 py-0.5 font-semibold"
        >
          Dismiss
        </button>
      </div>
      {report.diagnostics.length > 0 ? (
        <ul className="mt-2 flex max-h-36 flex-col gap-1 overflow-auto">
          {report.diagnostics.map((d, idx) => (
            <li key={`${d.file}-${d.line}-${idx}`}>
              <button
                type="button"
                onClick={() => onJumpToDiagnostic(d.file, d.line)}
                className="flex w-full items-start gap-2 rounded border p2a-bdr p2a-card px-2 py-1 text-left"
              >
                <span className="shrink-0 font-mono font-semibold p2a-tinf">
                  {d.file}:{d.line}
                </span>
                <span className="uppercase opacity-80">{d.severity}</span>
                <span className="min-w-0 flex-1">{d.message}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      <p className="mt-1.5 opacity-85">
        Offline static Rust check (syntax, duplicate addresses, secrets, IAM wildcards, unsafe provisioners/ports). Run{" "}
        <code className="font-mono">terraform plan</code> locally for full AWS provider schema checks.
      </p>
    </div>
  );
};

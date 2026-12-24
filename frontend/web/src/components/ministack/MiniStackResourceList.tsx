import React from "react";

import type { SandboxResourceOutcome, SandboxResourceSpec } from "../../api/types";
import {
  isConsoleCapable,
  SERVICE_LABELS,
  type MiniStackConsoleTarget
} from "./consoleSchemas";

export interface MiniStackResourceListProps {
  supportedList: SandboxResourceSpec[];
  unsupportedList: SandboxResourceOutcome[];
  outcomesByNode: Record<string, SandboxResourceOutcome>;
  onOpenConsole: (target: MiniStackConsoleTarget) => void;
}

export const MiniStackResourceList: React.FC<MiniStackResourceListProps> = ({
  supportedList,
  unsupportedList,
  outcomesByNode,
  onOpenConsole
}) => (
  <>
    <div className="space-y-1.5">
      <div className="flex items-center justify-between text-xs">
        <span className="font-semibold">Supported Resources ({supportedList.length})</span>
        {unsupportedList.length > 0 ? (
          <span className="p2a-muted">{unsupportedList.length} skipped</span>
        ) : null}
      </div>
      {supportedList.length === 0 ? (
        <div className="p2a-muted rounded-lg border p2a-bdr px-3 py-2 text-xs">
          No sandbox-capable nodes on this page.
        </div>
      ) : (
        <ul className="space-y-1.5">
          {supportedList.map((spec) => {
            const outcome = outcomesByNode[spec.node_id];
            const status = outcome?.status ?? "planned";
            const consoleTarget: MiniStackConsoleTarget = {
              nodeId: spec.node_id,
              label: spec.label,
              serviceKind: spec.service_kind,
              resourceName: spec.resource_name
            };
            return (
              <li
                key={spec.node_id}
                data-testid={`ministack-resource-${spec.node_id}`}
                className="rounded-lg border p2a-bdr p-2.5"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="truncate text-xs font-semibold">{spec.label}</div>
                    <div className="p2a-muted truncate font-mono text-[11px]">
                      {SERVICE_LABELS[spec.service_kind] ?? spec.service_kind} · {spec.resource_name}
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <span
                      data-testid={`ministack-status-${spec.node_id}`}
                      className={`rounded px-1.5 py-0.5 text-[10px] font-semibold ${
                        status === "deployed" || status === "already_exists"
                          ? "p2a-badge-success"
                          : status === "failed"
                            ? "p2a-badge-danger"
                            : "p2a-bg-ch p2a-muted"
                      }`}
                    >
                      {status === "already_exists"
                        ? "exists"
                        : status === "deleted"
                          ? "deleted"
                          : status}
                    </span>
                    {isConsoleCapable(spec.service_kind) ? (
                      <button
                        type="button"
                        data-testid={`ministack-open-console-${spec.node_id}`}
                        onClick={() => onOpenConsole(consoleTarget)}
                        className="p2a-hov rounded-md border px-2 py-0.5 text-[11px] font-medium"
                      >
                        Console
                      </button>
                    ) : null}
                  </div>
                </div>
                {outcome ? (
                  <div className="p2a-muted mt-1 flex items-center justify-between text-[11px]">
                    <span className="truncate">{outcome.message}</span>
                    <span className="ml-2 shrink-0 font-mono">{outcome.duration_ms} ms</span>
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}
    </div>

    {unsupportedList.length > 0 ? (
      <details className="rounded-lg border p2a-bdr p-2.5">
        <summary className="cursor-pointer text-xs font-semibold">
          Unsupported Nodes ({unsupportedList.length})
        </summary>
        <ul className="mt-2 space-y-1 text-[11px]">
          {unsupportedList.map((u) => (
            <li key={u.node_id} className="p2a-muted">
              <span className="p2a-txt font-medium">{u.label}</span> — {u.message}
            </li>
          ))}
        </ul>
      </details>
    ) : null}
  </>
);

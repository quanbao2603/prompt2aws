import React, { useCallback, useEffect, useMemo, useState } from "react";

import type { SandboxConsoleResponse } from "../../api/types";
import type { WorkbenchApiPort } from "../../api/services/workbenchApi";
import { IcoX } from "../SvgIcon";
import {
  getConsoleActions,
  SERVICE_LABELS,
  type ConsoleActionDef,
  type ConsoleFieldDef,
  type MiniStackConsoleTarget
} from "./consoleSchemas";

interface MiniStackConsoleModalProps {
  target: MiniStackConsoleTarget;
  endpoint: string;
  region: string;
  api: Pick<WorkbenchApiPort, "runMinistackConsole">;
  onClose: () => void;
}

function buildInitialValues(action: ConsoleActionDef): Record<string, string> {
  const out: Record<string, string> = {};
  for (const f of action.fields) {
    out[f.key] = f.defaultValue ?? "";
  }
  return out;
}

function buildPayloadFromValues(
  action: ConsoleActionDef,
  values: Record<string, string>
): { payload?: Record<string, unknown>; error?: string } {
  const payload: Record<string, unknown> = {};
  for (const f of action.fields) {
    const raw = values[f.key] ?? "";
    if (f.kind === "json") {
      const trimmed = raw.trim();
      if (!trimmed) continue;
      try {
        payload[f.key] = JSON.parse(trimmed);
      } catch {
        return { error: `Field "${f.label}" must be valid JSON.` };
      }
    } else if (raw.length > 0 || f.kind !== "text") {
      payload[f.key] = raw;
    }
  }
  return { payload };
}

export const MiniStackConsoleModal: React.FC<MiniStackConsoleModalProps> = ({
  target,
  endpoint,
  region,
  api,
  onClose
}) => {
  const actions = useMemo(() => getConsoleActions(target.serviceKind), [target.serviceKind]);
  const [activeActionId, setActiveActionId] = useState(actions[0]?.id ?? "");
  const activeAction = useMemo(
    () => actions.find((a) => a.id === activeActionId) ?? actions[0],
    [actions, activeActionId]
  );
  const [values, setValues] = useState<Record<string, string>>(() =>
    activeAction ? buildInitialValues(activeAction) : {}
  );
  const [busy, setBusy] = useState(false);
  const [response, setResponse] = useState<SandboxConsoleResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [livePoll, setLivePoll] = useState(false);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    if (!activeAction) return;
    setValues(buildInitialValues(activeAction));
    setLivePoll(false);
    setError(null);
  }, [activeAction]);

  const handleRun = useCallback(
    async (overrideValues?: Record<string, string>) => {
      if (!activeAction || !api.runMinistackConsole) return;
      const vals = overrideValues ?? values;
      const built = buildPayloadFromValues(activeAction, vals);
      if (built.error) {
        setError(built.error);
        return;
      }
      setError(null);
      setBusy(true);
      try {
        const res = await api.runMinistackConsole({
          endpoint,
          region,
          service_kind: target.serviceKind,
          resource_name: target.resourceName,
          action: activeAction.id,
          payload: built.payload ?? {}
        });
        setResponse(res);
      } catch (err) {
        setError(err instanceof Error ? err.message : "Console request failed.");
      } finally {
        setBusy(false);
      }
    },
    [activeAction, api, endpoint, region, target.resourceName, target.serviceKind, values]
  );

  useEffect(() => {
    if (!livePoll || !activeAction?.supportsLivePoll) return undefined;
    void handleRun();
    const timer = window.setInterval(() => {
      void handleRun();
    }, 2000);
    return () => {
      window.clearInterval(timer);
    };
  }, [livePoll, activeAction, handleRun]);

  const handleCopy = useCallback(() => {
    if (!response) return;
    const text = JSON.stringify(response.data, null, 2);
    if (navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(text).then(() => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1500);
      });
    }
  }, [response]);

  const updateField = (key: string, val: string) => {
    setValues((prev) => ({ ...prev, [key]: val }));
  };

  const renderField = (field: ConsoleFieldDef) => (
    <label key={field.key} className="block">
      <span className="p2a-sub mb-1 block text-[11px] font-medium">{field.label}</span>
      {field.kind === "select" ? (
        <select
          data-testid={`ministack-field-${field.key}`}
          value={values[field.key] ?? field.defaultValue ?? ""}
          onChange={(e) => updateField(field.key, e.target.value)}
          className="p2a-input w-full rounded-lg border px-2.5 py-1.5 text-xs"
        >
          {(field.options ?? []).map((opt) => (
            <option key={opt} value={opt}>
              {opt}
            </option>
          ))}
        </select>
      ) : field.kind === "textarea" || field.kind === "json" ? (
        <textarea
          data-testid={`ministack-field-${field.key}`}
          rows={field.kind === "json" ? 3 : 2}
          placeholder={field.placeholder}
          value={values[field.key] ?? ""}
          onChange={(e) => updateField(field.key, e.target.value)}
          className="p2a-input w-full rounded-lg border px-2.5 py-1.5 font-mono text-xs"
        />
      ) : (
        <input
          type="text"
          data-testid={`ministack-field-${field.key}`}
          placeholder={field.placeholder}
          value={values[field.key] ?? ""}
          onChange={(e) => updateField(field.key, e.target.value)}
          className="p2a-input w-full rounded-lg border px-2.5 py-1.5 text-xs"
        />
      )}
    </label>
  );

  return (
    <div
      role="presentation"
      onClick={onClose}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={`MiniStack Console — ${SERVICE_LABELS[target.serviceKind]}`}
        data-testid="ministack-console-modal"
        onClick={(e) => e.stopPropagation()}
        className="p2a-drawer p2a-sh flex max-h-[88vh] w-full max-w-3xl flex-col overflow-hidden rounded-2xl border"
      >
        <div className="p2a-bdr flex items-center justify-between gap-3 border-b px-4 py-3">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <span className="p2a-badge-success rounded-md border px-2 py-0.5 text-[11px] font-semibold">
                {SERVICE_LABELS[target.serviceKind]}
              </span>
              <h3 className="truncate text-sm font-semibold">{target.label}</h3>
              <code className="p2a-bg-ch p2a-muted rounded px-1.5 py-0.5 font-mono text-[11px]">
                {target.resourceName}
              </code>
            </div>
            <div className="p2a-muted mt-0.5 text-[11px]">
              Local Console · {endpoint} · {region}
            </div>
          </div>
          <button
            type="button"
            data-testid="ministack-console-close"
            onClick={onClose}
            aria-label="Close MiniStack Console"
            className="p2a-hov rounded-lg p-1.5"
          >
            <IcoX className="h-4 w-4" />
          </button>
        </div>

        <div className="p2a-bdr flex flex-wrap gap-1 border-b px-4 py-2">
          {actions.map((act) => (
            <button
              key={act.id}
              type="button"
              data-testid={`ministack-action-${act.id}`}
              onClick={() => setActiveActionId(act.id)}
              className={`rounded-lg px-2.5 py-1 text-xs font-medium ${
                activeActionId === act.id ? "p2a-navy" : "p2a-sub p2a-hov p2a-htxt"
              }`}
            >
              {act.label}
            </button>
          ))}
        </div>

        <div className="flex-1 space-y-3 overflow-auto px-4 py-3">
          {target.serviceKind === "secrets_manager" ? (
            <div className="p2a-btn-accent rounded-lg border px-3 py-2 text-xs">
              Secret values are always redacted by the Rust backend.
            </div>
          ) : null}

          {activeAction ? (
            <div className="space-y-2.5">
              <p className="p2a-muted text-xs">{activeAction.description}</p>
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                {(activeAction.fields ?? []).map((f) => renderField(f))}
              </div>
              <div className="flex flex-wrap items-center gap-2 pt-1">
                <button
                  type="button"
                  data-testid="ministack-console-run"
                  disabled={busy}
                  onClick={() => void handleRun()}
                  className="p2a-act p2a-bg-a rounded-lg px-3 py-1.5 text-xs font-semibold disabled:opacity-50"
                >
                  {busy ? "Running..." : `Run ${activeAction.label}`}
                </button>
                {activeAction.supportsLivePoll ? (
                  <button
                    type="button"
                    role="switch"
                    aria-checked={livePoll}
                    data-testid="ministack-logs-live-poll"
                    onClick={() => setLivePoll((v) => !v)}
                    className={`rounded-lg border px-2.5 py-1.5 text-xs font-medium ${
                      livePoll
                        ? "p2a-badge-success border-emerald-500"
                        : "p2a-btn-card p2a-hov"
                    }`}
                  >
                    {livePoll ? "Live Poll (2s): ON" : "Live Poll (2s): OFF"}
                  </button>
                ) : null}
              </div>
            </div>
          ) : (
            <div className="p2a-muted text-xs">No interactive console actions defined for this service.</div>
          )}

          {error ? (
            <div role="alert" className="p2a-badge-danger rounded-lg border px-3 py-2 text-xs">
              {error}
            </div>
          ) : null}

          {response ? (
            <div className="space-y-2 rounded-xl border p2a-bdr p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-xs">
                  <span
                    data-testid="ministack-console-status"
                    className={`rounded px-2 py-0.5 font-semibold ${
                      response.ok
                        ? "p2a-badge-success"
                        : "p2a-badge-danger"
                    }`}
                  >
                    HTTP {response.status_code} {response.ok ? "OK" : "ERR"}
                  </span>
                  <span className="p2a-muted">{response.message}</span>
                  <span data-testid="ministack-console-latency" className="p2a-muted font-mono">
                    {response.latency_ms} ms
                  </span>
                </div>
                <button
                  type="button"
                  data-testid="ministack-console-copy"
                  onClick={handleCopy}
                  className="p2a-hov rounded-md border px-2 py-0.5 text-[11px]"
                >
                  {copied ? "Copied!" : "Copy JSON"}
                </button>
              </div>
              <pre
                data-testid="ministack-console-output"
                className="p2a-bg-ch max-h-56 overflow-auto rounded-lg p-2.5 font-mono text-[11px] leading-relaxed"
              >
                {JSON.stringify(response.data, null, 2)}
              </pre>
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
};

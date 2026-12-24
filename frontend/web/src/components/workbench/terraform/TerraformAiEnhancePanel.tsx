import React, { useEffect, useState } from "react";

import type {
  IacAiEnhanceResponse,
  IacTargetFormat,
  SessionModelProfile
} from "../../../api/types";
import { DismissibleBanner } from "../../shell/DismissibleBanner";
import { IcoCheck, IcoLock, IcoLoader, IcoSparkles } from "../../SvgIcon";

const QUICK_INSTRUCTIONS: ReadonlyArray<[string, string]> = [
  ["Production HA & Alarms", "Configure production-ready Multi-AZ, CloudWatch alarms, log retention, and lifecycle best practices."],
  ["Hardened Security", "Enforce strict least-privilege IAM, encryption at rest/in transit, and block public access."],
  ["Cost-Optimized Dev", "Apply cost-conscious dev defaults with clear tagging and minimal retention."]
];

export type TerraformAiViewMode = "enhanced" | "diff" | "baseline";

export interface TerraformAiEnhancePanelProps {
  open: boolean;
  busy: boolean;
  error: string | null;
  onDismissError: () => void;
  enhancement: IacAiEnhanceResponse | null;
  viewMode: TerraformAiViewMode;
  onChangeViewMode: (mode: TerraformAiViewMode) => void;
  onDiscard: () => void;
  format: IacTargetFormat;
  sessionModels?: SessionModelProfile[];
  selectedModelKey?: string;
  onSelectModelKey?: (key: string) => void;
  onOpenApiKeys?: () => void;
  onRun: (modelKey: string, instructions: string) => void;
  onClose?: () => void;
}

export const TerraformAiEnhancePanel: React.FC<TerraformAiEnhancePanelProps> = ({
  open,
  busy,
  error,
  onDismissError,
  enhancement,
  viewMode,
  onChangeViewMode,
  onDiscard,
  format,
  sessionModels = [],
  selectedModelKey = "",
  onSelectModelKey,
  onOpenApiKeys,
  onRun,
  onClose
}) => {
  const [instructions, setInstructions] = useState("");
  const [modelChoice, setModelChoice] = useState(selectedModelKey);

  useEffect(() => {
    setModelChoice(selectedModelKey);
  }, [selectedModelKey]);

  if (!open) return null;

  const hasConfiguredModels = sessionModels.length > 0;
  const activeModelKey =
    modelChoice && (modelChoice === "" || sessionModels.some((m) => `profile:${m.id}` === modelChoice))
      ? modelChoice
      : "";

  return (
    <div
      className="flex flex-col gap-2.5 rounded-lg border p2a-bdr p2a-bg-s p-3"
      data-testid="terraform-ai-enhance-panel"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <IcoSparkles className="h-4 w-4 p2a-aws" />
          <span className="font-semibold p2a-sm p2a-txt">AI Enhance IaC</span>
          <span className="rounded p2a-chip px-1.5 py-0.5 font-mono p2a-xs p2a-sub">
            {format === "terraform" ? "Terraform HCL" : format === "cloudformation" ? "CloudFormation" : "CDK TS"}
          </span>
        </div>
        <div className="flex items-center gap-2">
          {onOpenApiKeys ? (
            <button
              type="button"
              data-testid="terraform-open-apikeys-btn"
              onClick={onOpenApiKeys}
              className="p2a-cbtn"
            >
              <IcoLock className="h-3 w-3" /> API Keys
            </button>
          ) : null}
          {onClose ? (
            <button type="button" onClick={onClose} className="p2a-cbtn">
              Close
            </button>
          ) : null}
        </div>
      </div>

      <p className="p2a-xs p2a-muted">
        Starts from the deterministic Rust baseline, lets AI add production details (alarms, retention, hardening), redacts
        secrets, and automatically runs offline Rust HCL validation. Never auto-deploys.
      </p>

      {!hasConfiguredModels ? (
        <div className="rounded border p2a-bdr p2a-card px-2.5 py-2 p2a-xs p2a-sub">
          No API key model configured yet — using <strong>Offline Mock (Demo)</strong>.{" "}
          {onOpenApiKeys ? (
            <button
              type="button"
              onClick={onOpenApiKeys}
              className="font-semibold underline p2a-aws"
            >
              Configure API Keys
            </button>
          ) : null}
        </div>
      ) : null}

      <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
        <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
          AI Model
          <select
            aria-label="AI Enhance Model"
            data-testid="terraform-ai-model-select"
            value={activeModelKey}
            disabled={busy}
            onChange={(e) => {
              setModelChoice(e.target.value);
              onSelectModelKey?.(e.target.value);
            }}
            className="p2a-ctl font-mono"
          >
            <option value="">Offline Mock (Demo — no API key)</option>
            {sessionModels.map((m) => {
              const ready = m.has_api_key || m.protocol === "ollama";
              return (
                <option key={m.id} value={`profile:${m.id}`}>
                  {m.provider_preset} · {m.model_id}{ready ? "" : " (needs API key)"}
                </option>
              );
            })}
          </select>
        </label>

        <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
          Extra Instructions (Optional)
          <input
            type="text"
            aria-label="AI Enhance Instructions"
            data-testid="terraform-ai-instructions-input"
            value={instructions}
            disabled={busy}
            onChange={(e) => setInstructions(e.target.value)}
            placeholder="e.g. Add Multi-AZ RDS, 30-day log retention, WAF rate limit"
            className="p2a-input rounded border px-2 py-1 text-xs"
          />
        </label>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap gap-1.5">
          {QUICK_INSTRUCTIONS.map(([label, text]) => (
            <button
              key={label}
              type="button"
              disabled={busy}
              onClick={() => setInstructions(text)}
              className="p2a-cbtn p2a-xs"
            >
              {label}
            </button>
          ))}
        </div>
        <button
          type="button"
          data-testid="terraform-ai-run-btn"
          disabled={busy}
          onClick={() => onRun(activeModelKey, instructions)}
          className="p2a-btn-amber p2a-xs"
        >
          {busy ? (
            <>
              <IcoLoader className="h-3.5 w-3.5 animate-spin" /> Enhancing...
            </>
          ) : (
            <>
              <IcoSparkles className="h-3.5 w-3.5" /> Generate Enhanced Code
            </>
          )}
        </button>
      </div>

      {error ? (
        <DismissibleBanner tone="danger" onDismiss={onDismissError}>
          {error}
        </DismissibleBanner>
      ) : null}

      {enhancement ? (
        <div
          className="flex flex-col gap-2 rounded border p2a-bdr p2a-card p-2.5 p2a-xs"
          data-testid="terraform-ai-enhance-result"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="p2a-badge-success inline-flex items-center gap-1 rounded border px-2 py-0.5 font-semibold">
                <IcoCheck className="h-3 w-3" /> Enhanced ({enhancement.provider_id} · {enhancement.model_id})
              </span>
              {enhancement.hcl_validation ? (
                <span
                  data-testid="terraform-ai-hcl-status"
                  className={`rounded border px-2 py-0.5 font-semibold ${
                    enhancement.hcl_validation.valid ? "p2a-badge-success" : "p2a-badge-danger"
                  }`}
                >
                  Rust HCL Validation: {enhancement.hcl_validation.valid ? "PASS" : "ERRORS"}
                </span>
              ) : null}
              {enhancement.prompt_redactions + enhancement.output_redactions > 0 ? (
                <span className="p2a-chip rounded px-2 py-0.5">
                  Redacted: {enhancement.prompt_redactions + enhancement.output_redactions}
                </span>
              ) : null}
            </div>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                data-testid="terraform-ai-view-enhanced"
                aria-pressed={viewMode === "enhanced"}
                onClick={() => onChangeViewMode("enhanced")}
                className={`p2a-cbtn ${viewMode === "enhanced" ? "p2a-navy" : ""}`}
              >
                AI Enhanced
              </button>
              <button
                type="button"
                data-testid="terraform-ai-view-diff"
                aria-pressed={viewMode === "diff"}
                onClick={() => onChangeViewMode("diff")}
                className={`p2a-cbtn ${viewMode === "diff" ? "p2a-navy" : ""}`}
              >
                Diff
              </button>
              <button
                type="button"
                data-testid="terraform-ai-view-baseline"
                aria-pressed={viewMode === "baseline"}
                onClick={() => onChangeViewMode("baseline")}
                className={`p2a-cbtn ${viewMode === "baseline" ? "p2a-navy" : ""}`}
              >
                Rust Baseline
              </button>
              <button
                type="button"
                data-testid="terraform-ai-discard-btn"
                onClick={onDiscard}
                className="p2a-cbtn"
              >
                Discard
              </button>
            </div>
          </div>

          <p className="p2a-txt" data-testid="terraform-ai-summary">{enhancement.summary}</p>

          {enhancement.highlights.length > 0 ? (
            <ul className="flex flex-wrap gap-1.5">
              {enhancement.highlights.map((h, idx) => (
                <li key={idx} className="rounded p2a-chip px-2 py-0.5 p2a-sub">
                  • {h}
                </li>
              ))}
            </ul>
          ) : null}

          {enhancement.changed_files.length > 0 ? (
            <div className="flex flex-wrap items-center gap-1.5 p2a-muted">
              <span className="font-semibold">Changed files:</span>
              {enhancement.changed_files.map((f) => (
                <span key={f} className="rounded border p2a-bdr px-1.5 py-0.5 font-mono p2a-tinf">
                  {f}
                </span>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
};

import React from "react";

import { IcoCheck, IcoLoader, IcoLock, IcoSparkles, IcoTrash, IcoX } from "../SvgIcon";

import type { ByokTestResult, SessionModelProfile } from "../../api/types";
import { formatProtocolBadge } from "./providerPresets";

const cardClass = (isSelected: boolean, extra = "") =>
  `${extra} rounded-xl border p2a-tr ${
    isSelected
      ? "p2a-b-aws p2a-acc p2a-qc-hit"
      : "p2a-card p2a-hb"
  }`;

const ActivePill = () => (
  <span className="p2a-btn-accent shrink-0 rounded-full border px-1.5 py-0.5 p2a-xs font-bold">
    Active
  </span>
);

export const TestResultBanner: React.FC<{ result: ByokTestResult; testId: string }> = ({
  result,
  testId
}) => (
  <div
    data-testid={testId}
    className={`mt-2 flex items-center justify-between gap-1 rounded-lg border px-2 py-1 p2a-xs font-medium ${
      result.ok ? "p2a-badge-success" : "p2a-badge-danger"
    }`}
  >
    <span className="inline-flex min-w-0 items-center gap-1 truncate">
      {result.ok ? <IcoCheck className="h-3 w-3 shrink-0" /> : <IcoX className="h-3 w-3 shrink-0" />}
      <span className="truncate">{result.status}: {result.message}</span>
    </span>
    <span className="shrink-0 font-mono">{result.latency_ms}ms</span>
  </div>
);

interface BuiltinModelCardProps {
  testId: string;
  deleteTestId: string;
  title: string;
  subtitle: string;
  subtitleMono?: boolean;
  deleteAriaLabel: string;
  deleteTitle: string;
  isSelected: boolean;
  busy: boolean;
  onSelect: () => void;
  onDelete: () => void;
}

export const BuiltinModelCard: React.FC<BuiltinModelCardProps> = ({
  testId,
  deleteTestId,
  title,
  subtitle,
  subtitleMono = false,
  deleteAriaLabel,
  deleteTitle,
  isSelected,
  busy,
  onSelect,
  onDelete
}) => (
  <div data-testid={testId} className={cardClass(isSelected, "flex w-full items-center justify-between gap-1.5 px-3 py-2")}>
    <button type="button" onClick={onSelect} className="min-w-0 flex-1 text-left">
      <div className="flex items-center gap-1.5">
        <span className="truncate font-semibold p2a-txt">{title}</span>
        <span className="rounded p2a-bg-ch px-1.5 py-0.5 p2a-xs font-medium p2a-sub">Built-in</span>
      </div>
      <div className={`mt-0.5 truncate p2a-xs p2a-muted ${subtitleMono ? "font-mono" : ""}`}>{subtitle}</div>
    </button>
    <div className="flex shrink-0 items-center gap-1.5">
      {isSelected ? <ActivePill /> : null}
      <button
        type="button"
        data-testid={deleteTestId}
        aria-label={deleteAriaLabel}
        title={deleteTitle}
        disabled={busy}
        onClick={onDelete}
        className="p2a-btn-danger rounded-lg border p-1 p2a-tr hover:opacity-85 disabled:opacity-40"
      >
        <IcoTrash className="h-3 w-3" />
      </button>
    </div>
  </div>
);

interface SessionModelCardProps {
  profile: SessionModelProfile;
  isSelected: boolean;
  isTesting: boolean;
  isDeleting: boolean;
  busy: boolean;
  testResult?: ByokTestResult;
  onSelect: () => void;
  onTest: () => void;
  onEdit?: () => void;
  onReplaceKey?: () => void;
  onDeleteKey?: () => void;
  onDelete: () => void;
}

export const SessionModelCard: React.FC<SessionModelCardProps> = ({
  profile,
  isSelected,
  isTesting,
  isDeleting,
  busy,
  testResult,
  onSelect,
  onTest,
  onEdit,
  onReplaceKey,
  onDeleteKey,
  onDelete
}) => (
  <div data-testid={`session-model-${profile.id}`} className={cardClass(isSelected, "p-2.5")}>
    <div className="flex items-start justify-between gap-1.5">
      <button type="button" onClick={onSelect} className="min-w-0 flex-1 text-left">
        <div className="flex items-center gap-1.5">
          <span className="truncate font-mono p2a-sm font-semibold p2a-txt">{profile.model_id}</span>
          {isSelected ? <ActivePill /> : null}
        </div>
        <div className="mt-1 flex flex-wrap items-center gap-1 p2a-xs">
          <span className="rounded p2a-bg-ch px-1.5 py-0.5 font-medium p2a-sub">
            {profile.provider_preset}
          </span>
          <span className="rounded p2a-ind px-1.5 py-0.5 font-medium">
            {formatProtocolBadge(profile.protocol)}
          </span>
          <span
            data-testid={`model-storage-badge-${profile.id}`}
            className={
              profile.storage_mode === "keyring"
                ? "p2a-badge-success rounded border px-1.5 py-0.5 font-semibold"
                : "rounded p2a-bg-ch px-1.5 py-0.5 font-medium p2a-muted"
            }
          >
            {profile.storage_mode === "keyring" ? "Saved (OS Keyring)" : "Session RAM-only"}
          </span>
          {profile.has_api_key ? (
            <span className="inline-flex items-center gap-0.5 font-medium p2a-tok">
              <IcoLock className="h-2.5 w-2.5" /> Key set
            </span>
          ) : null}
          {profile.reasoning_effort && profile.reasoning_effort !== "auto" ? (
            <span
              data-testid={`model-effort-badge-${profile.id}`}
              className="rounded border p2a-inf px-1.5 py-0.5 font-mono font-medium"
            >
              effort: {profile.reasoning_effort}
            </span>
          ) : null}
          {profile.max_output_tokens != null && profile.max_output_tokens > 0 ? (
            <span
              data-testid={`model-max-tokens-badge-${profile.id}`}
              className="rounded p2a-bg-ch px-1.5 py-0.5 font-mono font-medium p2a-sub"
            >
              max: {profile.max_output_tokens}
            </span>
          ) : null}
        </div>
        {profile.base_url ? (
          <div className="mt-1 truncate font-mono p2a-xs p2a-muted">
            {profile.base_url}
          </div>
        ) : null}
      </button>

      <div className="flex shrink-0 items-center gap-1">
        <button
          type="button"
          aria-label={`Test ${profile.model_id}`}
          title="Test model connection"
          disabled={isTesting || isDeleting || busy}
          onClick={onTest}
          className="p2a-btn-accent p2a-ib p2a-tr px-2 py-1 p2a-xs hover:opacity-85"
        >
          {isTesting ? <IcoLoader className="h-3 w-3 animate-spin" /> : <IcoSparkles className="h-3 w-3" />}
          Test
        </button>
        <button
          type="button"
          data-testid={`delete-model-${profile.id}`}
          aria-label={`Delete ${profile.model_id}`}
          title={profile.storage_mode === "keyring" ? "Remove model & wipe OS Keyring key" : "Remove model & wipe RAM key"}
          disabled={isDeleting || busy}
          onClick={onDelete}
          className="p2a-btn-danger p2a-ib p2a-tr p-1 hover:opacity-85"
        >
          {isDeleting ? <IcoLoader className="h-3 w-3 animate-spin" /> : <IcoTrash className="h-3 w-3" />}
        </button>
      </div>
    </div>

    {onEdit || onReplaceKey || (profile.has_api_key && onDeleteKey) ? (
      <div className="mt-1.5 flex flex-wrap items-center gap-1.5 p2a-xs">
        {([
          onEdit ? ([`edit-model-${profile.id}`, "Edit", undefined, "p2a-card p2a-sub p2a-hb-aws", onEdit] as const) : null,
          onReplaceKey && profile.protocol !== "ollama" ? ([`replace-key-${profile.id}`, "Replace Key", undefined, "p2a-card p2a-sub p2a-hb-aws", onReplaceKey] as const) : null,
          profile.has_api_key && onDeleteKey ? ([`delete-key-${profile.id}`, "Delete Key", `Delete key for ${profile.id}`, "p2a-btn-danger hover:opacity-85", onDeleteKey] as const) : null
        ]).map((row) =>
          row ? (
            <button key={row[0]} type="button" data-testid={row[0]} aria-label={row[2]} disabled={isDeleting || busy} onClick={row[4]} className={`${row[3]} rounded border px-1.5 py-0.5 font-medium disabled:opacity-40`}>
              {row[1]}
            </button>
          ) : null
        )}
      </div>
    ) : null}

    {testResult ? <TestResultBanner result={testResult} testId={`model-card-test-result-${profile.id}`} /> : null}
  </div>
);

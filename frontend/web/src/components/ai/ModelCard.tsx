import React from "react";
import { CheckCircle2, KeyRound, Loader2, Trash2, XCircle, Zap } from "lucide-react";

import type { ByokTestResult, SessionModelProfile } from "../../api/types";
import { formatProtocolBadge } from "./providerPresets";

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
  <div
    data-testid={testId}
    className={`flex w-full items-center justify-between gap-1.5 rounded-xl border px-3 py-2.5 transition ${
      isSelected
        ? "border-[#FF9900] bg-[var(--p2a-accent-bg)] ring-1 ring-[#FF9900]/40"
        : "p2a-card hover:border-[var(--p2a-border-strong)]"
    }`}
  >
    <button type="button" onClick={onSelect} className="min-w-0 flex-1 text-left">
      <div className="flex items-center gap-1.5">
        <span className="truncate font-semibold text-[var(--p2a-text)]">{title}</span>
        <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 text-[9px] font-medium text-[var(--p2a-text-secondary)]">
          Built-in
        </span>
      </div>
      <div
        className={`mt-0.5 truncate text-[10px] text-[var(--p2a-text-muted)] ${subtitleMono ? "font-mono" : ""}`}
      >
        {subtitle}
      </div>
    </button>
    <div className="flex shrink-0 items-center gap-1.5">
      {isSelected ? (
        <span className="p2a-btn-accent shrink-0 rounded-full border px-2 py-0.5 text-[9px] font-bold">
          Active
        </span>
      ) : null}
      <button
        type="button"
        data-testid={deleteTestId}
        aria-label={deleteAriaLabel}
        title={deleteTitle}
        disabled={busy}
        onClick={onDelete}
        className="p2a-btn-danger rounded-lg border p-1 transition hover:opacity-85 disabled:opacity-40"
      >
        <Trash2 className="h-3 w-3" />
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
  <div
    data-testid={`session-model-${profile.id}`}
    className={`rounded-xl border p-2.5 transition ${
      isSelected
        ? "border-[#FF9900] bg-[var(--p2a-accent-bg)] ring-1 ring-[#FF9900]/40"
        : "p2a-card hover:border-[var(--p2a-border-strong)]"
    }`}
  >
    <div className="flex items-start justify-between gap-1.5">
      <button type="button" onClick={onSelect} className="min-w-0 flex-1 text-left">
        <div className="flex items-center gap-1.5">
          <span className="truncate font-mono text-[11px] font-semibold text-[var(--p2a-text)]">
            {profile.model_id}
          </span>
          {isSelected ? (
            <span className="p2a-btn-accent shrink-0 rounded-full border px-1.5 py-0.5 text-[9px] font-bold">
              Active
            </span>
          ) : null}
        </div>
        <div className="mt-1 flex flex-wrap items-center gap-1 text-[10px]">
          <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-medium text-[var(--p2a-text-secondary)]">
            {profile.provider_preset}
          </span>
          <span className="rounded bg-[var(--p2a-indigo-bg)] px-1.5 py-0.5 font-medium text-[var(--p2a-indigo-text)]">
            {formatProtocolBadge(profile.protocol)}
          </span>
          <span
            data-testid={`model-storage-badge-${profile.id}`}
            className={
              profile.storage_mode === "keyring"
                ? "p2a-badge-success rounded border px-1.5 py-0.5 font-semibold"
                : "rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-medium text-[var(--p2a-text-muted)]"
            }
          >
            {profile.storage_mode === "keyring" ? "Saved (OS Keyring)" : "Session RAM-only"}
          </span>
          {profile.has_api_key ? (
            <span className="inline-flex items-center gap-0.5 font-medium text-[var(--p2a-success-text)]">
              <KeyRound className="h-2.5 w-2.5" /> Key set
            </span>
          ) : null}
        </div>
        {profile.base_url ? (
          <div className="mt-1 truncate font-mono text-[9px] text-[var(--p2a-text-muted)]">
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
          className="p2a-btn-accent inline-flex items-center gap-0.5 rounded-lg border px-2 py-1 text-[10px] font-semibold transition hover:opacity-85 disabled:opacity-40"
        >
          {isTesting ? <Loader2 className="h-3 w-3 animate-spin" /> : <Zap className="h-3 w-3" />}
          Test
        </button>
        <button
          type="button"
          data-testid={`delete-model-${profile.id}`}
          aria-label={`Delete ${profile.model_id}`}
          title="Remove model & wipe RAM key"
          disabled={isDeleting || busy}
          onClick={onDelete}
          className="p2a-btn-danger rounded-lg border p-1 transition hover:opacity-85 disabled:opacity-40"
        >
          {isDeleting ? <Loader2 className="h-3 w-3 animate-spin" /> : <Trash2 className="h-3 w-3" />}
        </button>
      </div>
    </div>

    {onEdit || onReplaceKey || (profile.has_api_key && onDeleteKey) ? (
      <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-[10px]">
        {onEdit ? (
          <button
            type="button"
            data-testid={`edit-model-${profile.id}`}
            disabled={isDeleting || busy}
            onClick={onEdit}
            className="p2a-card rounded border px-1.5 py-0.5 font-medium text-[var(--p2a-text-secondary)] hover:border-[#FF9900] disabled:opacity-40"
          >
            Edit
          </button>
        ) : null}
        {onReplaceKey && profile.protocol !== "ollama" ? (
          <button
            type="button"
            data-testid={`replace-key-${profile.id}`}
            disabled={isDeleting || busy}
            onClick={onReplaceKey}
            className="p2a-card rounded border px-1.5 py-0.5 font-medium text-[var(--p2a-text-secondary)] hover:border-[#FF9900] disabled:opacity-40"
          >
            Replace Key
          </button>
        ) : null}
        {profile.has_api_key && onDeleteKey ? (
          <button
            type="button"
            data-testid={`delete-key-${profile.id}`}
            aria-label={`Delete key for ${profile.id}`}
            disabled={isDeleting || busy}
            onClick={onDeleteKey}
            className="p2a-btn-danger rounded border px-1.5 py-0.5 font-medium hover:opacity-85 disabled:opacity-40"
          >
            Delete Key
          </button>
        ) : null}
      </div>
    ) : null}

    {testResult ? (
      <div
        data-testid={`model-card-test-result-${profile.id}`}
        className={`mt-2 flex items-center justify-between gap-1 rounded-lg border px-2 py-1 text-[10px] font-medium ${
          testResult.ok ? "p2a-badge-success" : "p2a-badge-danger"
        }`}
      >
        <span className="inline-flex min-w-0 items-center gap-1 truncate">
          {testResult.ok ? (
            <CheckCircle2 className="h-3 w-3 shrink-0" />
          ) : (
            <XCircle className="h-3 w-3 shrink-0" />
          )}
          <span className="truncate">
            {testResult.status}: {testResult.message}
          </span>
        </span>
        <span className="shrink-0 font-mono">{testResult.latency_ms}ms</span>
      </div>
    ) : null}
  </div>
);

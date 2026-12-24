import React from "react";

import { IcoCheck, IcoLoader, IcoLock, IcoSparkles, IcoTrash, IcoX } from "../../SvgIcon";
import { DismissBtn } from "../../shell/DismissibleBanner";

import type { ByokTestResult, SessionModelProfile } from "../../../api/types";

const cardClass = (isSelected: boolean, extra = "") =>
  `${extra} rounded-xl border p2a-tr ${isSelected ? "p2a-bg-a p2a-bdr-st" : "p2a-card p2a-hb"}`;

const ActivePill = () => (
  <span className="p2a-bg-ch p2a-bdr p2a-txt inline-flex shrink-0 items-center gap-1 rounded-full border px-2 py-0.5 p2a-xs font-semibold">
    <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full p2a-bg-aws" />
    Active
  </span>
);

export const TestResultBanner: React.FC<{ result: ByokTestResult; testId: string; onDismiss?: () => void }> = ({
  result,
  testId,
  onDismiss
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
    <span className="flex shrink-0 items-center gap-1">
      <span className="font-mono">{result.latency_ms}ms</span>
      {onDismiss ? <DismissBtn onClick={onDismiss} label="Dismiss test result" sm /> : null}
    </span>
  </div>
);

interface SessionModelCardProps {
  profile: SessionModelProfile;
  isSelected: boolean;
  isTesting: boolean;
  isDeleting: boolean;
  busy: boolean;
  testResult?: ByokTestResult;
  onDismissTestResult?: () => void;
  onSelect: () => void;
  onTest: () => void;
  onEdit?: () => void;
  onReplaceKey?: () => void;
  onDeleteKey?: () => void;
  onDelete: () => void;
}

export const SessionModelCard: React.FC<SessionModelCardProps> = ({
  profile, isSelected, isTesting, isDeleting, busy, testResult, onDismissTestResult, onSelect, onTest, onEdit, onReplaceKey, onDeleteKey, onDelete
}) => (
  <div data-testid={`session-model-${profile.id}`} className={cardClass(isSelected, "p-2.5")}>
    <div className="flex items-start justify-between gap-1.5">
      <button type="button" onClick={onSelect} className="min-w-0 flex-1 text-left">
        <div className="flex items-center gap-1.5">
          <span className="truncate font-mono p2a-sm font-semibold p2a-txt">{profile.model_id}</span>
          {isSelected ? <ActivePill /> : null}
        </div>
        <div className="mt-1 flex flex-wrap items-center gap-1.5 p2a-xs">
          <span className="font-medium p2a-sub">{profile.provider_preset}</span>
          <span aria-hidden="true" className="p2a-muted">·</span>
          <span data-testid={`model-storage-badge-${profile.id}`} className="p2a-muted">
            {profile.storage_mode === "keyring" ? "Saved (OS Keyring)" : "Session RAM-only"}
          </span>
          {profile.has_api_key ? (
            <>
              <span aria-hidden="true" className="p2a-muted">·</span>
              <span className="inline-flex items-center gap-0.5 p2a-sub"><IcoLock className="h-2.5 w-2.5" /> Key set</span>
            </>
          ) : null}
          {profile.reasoning_effort && profile.reasoning_effort !== "auto" ? <span data-testid={`model-effort-badge-${profile.id}`} className="rounded p2a-bg-ch border p2a-bdr px-1.5 py-0.5 font-mono p2a-sub">effort: {profile.reasoning_effort}</span> : null}
          {profile.max_output_tokens != null && profile.max_output_tokens > 0 ? <span data-testid={`model-max-tokens-badge-${profile.id}`} className="rounded p2a-bg-ch border p2a-bdr px-1.5 py-0.5 font-mono p2a-sub">max: {profile.max_output_tokens}</span> : null}
        </div>
        {profile.base_url ? <div className="mt-1 truncate font-mono p2a-xs p2a-muted">{profile.base_url}</div> : null}
      </button>

      <div className="flex shrink-0 items-center gap-1">
        <button type="button" aria-label={`Test ${profile.model_id}`} title="Test model connection" disabled={isTesting || isDeleting || busy} onClick={onTest} className="p2a-btn-card px-2 py-1 p2a-xs">
          {isTesting ? <IcoLoader className="h-3 w-3 animate-spin" /> : <IcoSparkles className="h-3 w-3" />} Test
        </button>
        <button type="button" data-testid={`delete-model-${profile.id}`} aria-label={`Delete ${profile.model_id}`} title={profile.storage_mode === "keyring" ? "Remove model & Keyring key" : "Remove model & RAM key"} disabled={isDeleting || busy} onClick={onDelete} className="p2a-close p2a-hdng rounded-lg p-1.5">
          {isDeleting ? <IcoLoader className="h-3 w-3 animate-spin" /> : <IcoTrash className="h-3 w-3" />}
        </button>
      </div>
    </div>

    {onEdit || onReplaceKey || (profile.has_api_key && onDeleteKey) ? (
      <div className="mt-2.5 flex flex-wrap items-center gap-1.5 border-t p2a-bdr-s pt-2 p2a-xs">
        {([
          onEdit ? [`edit-model-${profile.id}`, "Edit", undefined, "p2a-btn-card p2a-sub", onEdit] : null,
          onReplaceKey && profile.protocol !== "ollama" ? [`replace-key-${profile.id}`, "Replace Key", undefined, "p2a-btn-card p2a-sub", onReplaceKey] : null,
          profile.has_api_key && onDeleteKey ? [`delete-key-${profile.id}`, "Delete Key", `Delete key for ${profile.id}`, "p2a-btn-card p2a-hdng p2a-muted", onDeleteKey] : null
        ] as Array<readonly [string, string, string | undefined, string, () => void] | null>).map((r) =>
          r ? <button key={r[0]} type="button" data-testid={r[0]} aria-label={r[2]} disabled={isDeleting || busy} onClick={r[4]} className={`${r[3]} px-2 py-0.5 p2a-xs disabled:opacity-40`}>{r[1]}</button> : null
        )}
      </div>
    ) : null}

    {testResult ? <TestResultBanner result={testResult} testId={`model-card-test-result-${profile.id}`} onDismiss={onDismissTestResult} /> : null}
  </div>
);

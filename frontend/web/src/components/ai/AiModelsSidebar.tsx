import React, { useState } from "react";

import { IcoChevron, IcoLoader, IcoShield, IcoSliders, IcoTrash, IcoX } from "../SvgIcon";

import type {
  ByokTestResult,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../api/types";
import { AddModelForm } from "./AddModelForm";
import { BuiltinModelCard, SessionModelCard } from "./ModelCard";
import { errText } from "./providerPresets";

export interface AiModelsSidebarProps {
  sessionModels: SessionModelProfile[];
  selectedModelKey: string;
  hiddenBuiltins?: string[];
  busy?: boolean;
  onSelectModelKey: (key: string) => void;
  onHideBuiltin?: (key: string) => void;
  onRestoreBuiltins?: () => void;
  onSaveModel: (input: SaveSessionModelInput) => Promise<SessionModelProfile>;
  onDeleteModel: (id: string) => Promise<void>;
  onTestModel: (input: TestSessionModelInput) => Promise<ByokTestResult>;
  onBack?: () => void;
  onClose?: () => void;
}

export const AiModelsSidebar: React.FC<AiModelsSidebarProps> = ({
  sessionModels,
  selectedModelKey,
  hiddenBuiltins = [],
  busy = false,
  onSelectModelKey,
  onHideBuiltin,
  onRestoreBuiltins,
  onSaveModel,
  onDeleteModel,
  onTestModel,
  onBack,
  onClose
}) => {
  const [formMessage, setFormMessage] = useState<{ kind: "ok" | "err"; text: string } | null>(null);
  const [testingCardId, setTestingCardId] = useState<string | null>(null);
  const [deletingCardId, setDeletingCardId] = useState<string | null>(null);
  const [clearingCustom, setClearingCustom] = useState(false);
  const [editingProfile, setEditingProfile] = useState<SessionModelProfile | null>(null);
  const [replaceKeyInitially, setReplaceKeyInitially] = useState(false);
  const [cardTestResults, setCardTestResults] = useState<Record<string, ByokTestResult>>({});

  const handleTestCard = async (profile: SessionModelProfile) => {
    setTestingCardId(profile.id);
    try {
      const res = await onTestModel({
        profile_id: profile.id, protocol: profile.protocol, model_id: profile.model_id, base_url: profile.base_url ?? undefined
      });
      setCardTestResults((prev) => ({ ...prev, [profile.id]: res }));
    } catch (err) {
      setCardTestResults((prev) => ({
        ...prev,
        [profile.id]: { provider: profile.protocol, ok: false, status: "error", message: errText(err), latency_ms: 0 }
      }));
    } finally {
      setTestingCardId(null);
    }
  };

  const runCardAction = async (id: string, fn: () => Promise<string>) => {
    setDeletingCardId(id);
    try {
      setFormMessage({ kind: "ok", text: await fn() });
    } catch (err) {
      setFormMessage({ kind: "err", text: errText(err) });
    } finally {
      setDeletingCardId(null);
    }
  };

  const handleDeleteKeyCard = (p: SessionModelProfile) =>
    runCardAction(p.id, async () => {
      await onSaveModel({
        id: p.id, provider_preset: p.provider_preset, protocol: p.protocol,
        model_id: p.model_id, base_url: p.base_url ?? null, clear_api_key: true,
        ...(p.reasoning_effort !== undefined ? { reasoning_effort: p.reasoning_effort } : {}),
        ...(p.max_output_tokens !== undefined ? { max_output_tokens: p.max_output_tokens } : {})
      });
      return `Deleted stored key for "${p.model_id}".`;
    });

  const handleDeleteCard = (p: SessionModelProfile) =>
    runCardAction(p.id, async () => {
      await onDeleteModel(p.id);
      if (editingProfile?.id === p.id) setEditingProfile(null);
      setCardTestResults((prev) => { const n = { ...prev }; delete n[p.id]; return n; });
      return `Removed "${p.model_id}" from configured models.`;
    });

  const handleClearCustomModels = async () => {
    if (sessionModels.length === 0) return;
    setClearingCustom(true);
    try {
      for (const p of [...sessionModels]) await onDeleteModel(p.id);
      setCardTestResults({});
      setFormMessage({ kind: "ok", text: `Removed ${sessionModels.length} custom models.` });
    } catch (err) {
      setFormMessage({ kind: "err", text: errText(err) });
    } finally {
      setClearingCustom(false);
    }
  };

  const handleHideBuiltinCard = (key: string, label: string) => {
    onHideBuiltin?.(key);
    setFormMessage({ kind: "ok", text: `Removed "${label}" from configured models.` });
  };

  const handleRestoreBuiltinsClick = () => {
    onRestoreBuiltins?.();
    setFormMessage({ kind: "ok", text: "Restored built-in models." });
  };

  const showMock = !hiddenBuiltins.includes("builtin:mock");
  const showOllama = !hiddenBuiltins.includes("builtin:ollama");
  const hasKeyring = sessionModels.some((m) => m.storage_mode === "keyring");
  const totalVisibleModels = (showMock ? 1 : 0) + (showOllama ? 1 : 0) + sessionModels.length;

  const headerBtnCls = "p2a-btn-accent p2a-ib px-1.5 py-0.5 p2a-xs";

  return (
    <div
      data-testid="ai-models-sidebar"
      className="p2a-panel flex min-h-0 flex-1 flex-col overflow-hidden text-xs"
    >
      <div className="flex shrink-0 items-center justify-between gap-1.5 border-b p2a-bdr p2a-bg-h px-3 py-2">
        <div className="flex min-w-0 items-center gap-1.5">
          {onBack ? (
            <button type="button" data-testid="ai-models-back-btn" onClick={onBack} aria-label="Back to AI Architect" title="Back to AI Architect" className="p2a-card p2a-ib shrink-0 px-2 py-1 p2a-sm">
              <IcoChevron className="h-3 w-3" style={{ transform: "rotate(90deg)" }} />
              <span>Back</span>
            </button>
          ) : null}
          <IcoSliders className="h-3.5 w-3.5 shrink-0 p2a-aws" />
          <span className="truncate text-sm font-semibold p2a-txt">AI Models</span>
          <span className="p2a-badge-success inline-flex shrink-0 items-center gap-0.5 rounded-full border px-1.5 py-0.5 p2a-xs font-semibold">
            <IcoShield className="h-2.5 w-2.5" />
            {hasKeyring ? "OS Keyring" : "RAM-Only"}
          </span>
        </div>
        {onClose ? <button type="button" onClick={onClose} aria-label="Close AI Architect panel" className="p2a-close shrink-0 rounded-lg"><IcoX className="h-3.5 w-3.5" /></button> : null}
      </div>

      <div className="p2a-s3 min-h-0 flex-1 overflow-y-auto p-3">
        <section aria-label="Configured Models" className="p2a-s2">
          <div className="flex flex-wrap items-center justify-between gap-1.5">
            <h2 className="p2a-xs font-semibold p2a-muted uppercase">
              Configured Models ({totalVisibleModels})
            </h2>
            <div className="flex items-center gap-1.5">
              {hiddenBuiltins.length > 0 && onRestoreBuiltins ? (
                <button type="button" data-testid="restore-builtin-models-btn" disabled={busy} onClick={handleRestoreBuiltinsClick} className={headerBtnCls}>
                  Restore built-ins
                </button>
              ) : null}
              {sessionModels.length > 1 ? (
                <button
                  type="button"
                  data-testid="clear-custom-models-btn"
                  disabled={clearingCustom || busy}
                  onClick={() => void handleClearCustomModels()}
                  className="p2a-btn-danger p2a-ib px-1.5 py-0.5 p2a-xs"
                >
                  {clearingCustom ? <IcoLoader className="h-2.5 w-2.5 animate-spin" /> : <IcoTrash className="h-2.5 w-2.5" />}
                  Clear custom
                </button>
              ) : null}
              {hiddenBuiltins.length === 0 && sessionModels.length <= 1 ? (
                <span className="p2a-xs p2a-muted">Click to activate</span>
              ) : null}
            </div>
          </div>

          <div className="p2a-s1">
              {totalVisibleModels === 0 ? (
              <div
                data-testid="configured-models-empty"
                className="rounded-lg border border-dashed p2a-bdr-st p2a-bg-s p-3 text-center p2a-sub"
              >
                <p className="mb-2 p2a-sm">No active models.</p>
                {onRestoreBuiltins ? (
                  <button type="button" data-testid="empty-restore-builtin-models-btn" disabled={busy} onClick={handleRestoreBuiltinsClick} className={headerBtnCls}>
                    Restore built-ins
                  </button>
                ) : null}
              </div>
            ) : null}

            {(["mock", "ollama"] as const)
              .filter((k) => !hiddenBuiltins.includes(`builtin:${k}`))
              .map((k) => {
                const isMock = k === "mock";
                const title = isMock ? "Mock (Offline)" : "Ollama (Local — llama3.1:8b)";
                return (
                  <BuiltinModelCard
                    key={k}
                    testId={`model-card-builtin-${k}`}
                    deleteTestId={`delete-model-builtin-${k}`}
                    title={title}
                    subtitle={isMock ? "Offline · zero network" : "http://127.0.0.1:11434"}
                    subtitleMono={!isMock}
                    deleteAriaLabel={`Delete ${title}`}
                    deleteTitle={`Remove ${title}`}
                    isSelected={selectedModelKey === `builtin:${k}`}
                    busy={busy}
                    onSelect={() => onSelectModelKey(`builtin:${k}`)}
                    onDelete={() => handleHideBuiltinCard(`builtin:${k}`, title)}
                  />
                );
              })}

            {sessionModels.map((profile) => (
              <SessionModelCard
                key={profile.id}
                profile={profile}
                isSelected={selectedModelKey === `profile:${profile.id}`}
                isTesting={testingCardId === profile.id}
                isDeleting={deletingCardId === profile.id}
                busy={busy || clearingCustom}
                testResult={cardTestResults[profile.id]}
                onSelect={() => onSelectModelKey(`profile:${profile.id}`)}
                onTest={() => void handleTestCard(profile)}
                onEdit={() => {
                  setEditingProfile(profile);
                  setReplaceKeyInitially(false);
                  setFormMessage(null);
                }}
                onReplaceKey={() => {
                  setEditingProfile(profile);
                  setReplaceKeyInitially(true);
                  setFormMessage(null);
                }}
                onDeleteKey={() => void handleDeleteKeyCard(profile)}
                onDelete={() => void handleDeleteCard(profile)}
              />
            ))}
          </div>
        </section>

        <AddModelForm
          busy={busy}
          editingProfile={editingProfile}
          replaceKeyInitially={replaceKeyInitially}
          externalMessage={formMessage}
          onStatusMessage={setFormMessage}
          onCancelEdit={() => {
            setEditingProfile(null);
            setReplaceKeyInitially(false);
          }}
          onDeleteKey={editingProfile ? () => handleDeleteKeyCard(editingProfile) : undefined}
          onSaveModel={onSaveModel}
          onTestModel={onTestModel}
        />
      </div>
    </div>
  );
};

export default AiModelsSidebar;

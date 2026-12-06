import React, { useState } from "react";
import { ArrowLeft, Cpu, Loader2, RotateCcw, ShieldCheck, Trash2, X } from "lucide-react";

import type {
  ByokTestResult,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../api/types";
import { AddModelForm } from "./AddModelForm";
import { BuiltinModelCard, SessionModelCard } from "./ModelCard";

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
        [profile.id]: { provider: profile.protocol, ok: false, status: "error", message: err instanceof Error ? err.message : String(err), latency_ms: 0 }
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
      setFormMessage({ kind: "err", text: err instanceof Error ? err.message : String(err) });
    } finally {
      setDeletingCardId(null);
    }
  };

  const handleDeleteKeyCard = (p: SessionModelProfile) =>
    runCardAction(p.id, async () => {
      await onSaveModel({
        id: p.id, provider_preset: p.provider_preset, protocol: p.protocol,
        model_id: p.model_id, base_url: p.base_url ?? null, clear_api_key: true
      });
      return `Deleted stored key for "${p.model_id}".`;
    });

  const handleDeleteCard = (p: SessionModelProfile) =>
    runCardAction(p.id, async () => {
      await onDeleteModel(p.id);
      if (editingProfile?.id === p.id) setEditingProfile(null);
      setCardTestResults((prev) => { const n = { ...prev }; delete n[p.id]; return n; });
      return `Removed "${p.model_id}".`;
    });

  const handleClearCustomModels = async () => {
    if (sessionModels.length === 0) return;
    setClearingCustom(true);
    try {
      for (const p of [...sessionModels]) await onDeleteModel(p.id);
      setCardTestResults({});
      setFormMessage({ kind: "ok", text: `Removed ${sessionModels.length} custom models.` });
    } catch (err) {
      setFormMessage({ kind: "err", text: err instanceof Error ? err.message : String(err) });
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

  const headerBtnCls = "p2a-btn-accent inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-[10px] font-semibold disabled:opacity-40";

  return (
    <div
      data-testid="ai-models-sidebar"
      className="p2a-panel flex min-h-0 flex-1 flex-col overflow-hidden text-xs"
    >
      <div className="flex shrink-0 items-center justify-between gap-1.5 border-b border-[var(--p2a-border)] bg-[var(--p2a-surface-header)] px-3 py-2.5">
        <div className="flex min-w-0 items-center gap-1.5">
          {onBack ? (
            <button
              type="button"
              data-testid="ai-models-back-btn"
              onClick={onBack}
              aria-label="Back to AI Architect"
              title="Back to AI Architect"
              className="p2a-card inline-flex shrink-0 items-center gap-1 rounded-lg border px-2 py-1 text-[11px] font-semibold transition hover:border-[#FF9900]"
            >
              <ArrowLeft className="h-3 w-3" />
              <span>Back</span>
            </button>
          ) : null}
          <Cpu className="h-3.5 w-3.5 shrink-0 text-[#FF9900]" />
          <span className="truncate text-[13px] font-semibold tracking-tight text-[var(--p2a-text)]">
            AI Models
          </span>
          <span className="p2a-badge-success inline-flex shrink-0 items-center gap-0.5 rounded-full border px-1.5 py-0.5 text-[9px] font-semibold">
            <ShieldCheck className="h-2.5 w-2.5" />
            {hasKeyring ? "OS Keyring" : "RAM-Only"}
          </span>
        </div>
        {onClose ? (
          <button
            type="button"
            onClick={onClose}
            aria-label="Close AI Architect panel"
            className="shrink-0 rounded-lg p-1 text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        ) : null}
      </div>

      <div className="min-h-0 flex-1 space-y-3.5 overflow-y-auto p-3.5">
        <section aria-label="Configured Models" className="space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-1.5">
            <h2 className="text-[10px] font-semibold tracking-wider text-[var(--p2a-text-muted)] uppercase">
              Configured Models ({totalVisibleModels})
            </h2>
            <div className="flex items-center gap-1.5">
              {hiddenBuiltins.length > 0 && onRestoreBuiltins ? (
                <button type="button" data-testid="restore-builtin-models-btn" disabled={busy} onClick={handleRestoreBuiltinsClick} className={headerBtnCls}>
                  <RotateCcw className="h-2.5 w-2.5" /> Restore built-ins
                </button>
              ) : null}
              {sessionModels.length > 1 ? (
                <button
                  type="button"
                  data-testid="clear-custom-models-btn"
                  disabled={clearingCustom || busy}
                  onClick={() => void handleClearCustomModels()}
                  className="p2a-btn-danger inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-[10px] font-semibold transition hover:opacity-85 disabled:opacity-40"
                >
                  {clearingCustom ? (
                    <Loader2 className="h-2.5 w-2.5 animate-spin" />
                  ) : (
                    <Trash2 className="h-2.5 w-2.5" />
                  )}
                  Clear custom
                </button>
              ) : null}
              {hiddenBuiltins.length === 0 && sessionModels.length <= 1 ? (
                <span className="text-[10px] text-[var(--p2a-text-muted)]">Click to activate</span>
              ) : null}
            </div>
          </div>

          <div className="space-y-1.5">
              {totalVisibleModels === 0 ? (
              <div
                data-testid="configured-models-empty"
                className="rounded-xl border border-dashed border-[var(--p2a-border-strong)] bg-[var(--p2a-surface-subtle)] p-3 text-center text-[var(--p2a-text-secondary)]"
              >
                <p className="mb-2 text-[11px]">No active models.</p>
                {onRestoreBuiltins ? (
                  <button type="button" data-testid="empty-restore-builtin-models-btn" disabled={busy} onClick={handleRestoreBuiltinsClick} className={headerBtnCls}>
                    <RotateCcw className="h-3 w-3" /> Restore built-ins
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
                    subtitle={isMock ? "Deterministic offline engine · zero network" : "http://127.0.0.1:11434"}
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

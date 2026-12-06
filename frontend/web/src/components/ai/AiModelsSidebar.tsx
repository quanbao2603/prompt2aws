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
        profile_id: profile.id,
        protocol: profile.protocol,
        model_id: profile.model_id,
        base_url: profile.base_url ?? undefined
      });
      setCardTestResults((prev) => ({ ...prev, [profile.id]: res }));
    } catch (err) {
      setCardTestResults((prev) => ({
        ...prev,
        [profile.id]: {
          provider: profile.protocol,
          ok: false,
          status: "error",
          message: err instanceof Error ? err.message : String(err),
          latency_ms: 0
        }
      }));
    } finally {
      setTestingCardId(null);
    }
  };

  const handleDeleteKeyCard = async (profile: SessionModelProfile) => {
    setDeletingCardId(profile.id);
    try {
      await onSaveModel({
        id: profile.id,
        provider_preset: profile.provider_preset,
        protocol: profile.protocol,
        model_id: profile.model_id,
        base_url: profile.base_url ?? null,
        clear_api_key: true
      });
      setFormMessage({ kind: "ok", text: `Deleted stored key for "${profile.model_id}".` });
    } catch (err) {
      setFormMessage({ kind: "err", text: err instanceof Error ? err.message : String(err) });
    } finally {
      setDeletingCardId(null);
    }
  };

  const handleDeleteCard = async (profile: SessionModelProfile) => {
    setDeletingCardId(profile.id);
    try {
      await onDeleteModel(profile.id);
      if (editingProfile?.id === profile.id) setEditingProfile(null);
      setCardTestResults((prev) => {
        const next = { ...prev };
        delete next[profile.id];
        return next;
      });
      setFormMessage({
        kind: "ok",
        text: `Removed "${profile.model_id}" and wiped its stored key.`
      });
    } catch (err) {
      setFormMessage({ kind: "err", text: err instanceof Error ? err.message : String(err) });
    } finally {
      setDeletingCardId(null);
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

  const handleClearCustomModels = async () => {
    if (sessionModels.length === 0) return;
    setClearingCustom(true);
    let removedCount = 0;
    try {
      for (const profile of [...sessionModels]) {
        await onDeleteModel(profile.id);
        removedCount += 1;
        setCardTestResults((prev) => {
          const next = { ...prev };
          delete next[profile.id];
          return next;
        });
      }
      setFormMessage({
        kind: "ok",
        text: `Removed ${removedCount} custom models and wiped their RAM keys.`
      });
    } catch (err) {
      setFormMessage({ kind: "err", text: err instanceof Error ? err.message : String(err) });
    } finally {
      setClearingCustom(false);
    }
  };

  const showMock = !hiddenBuiltins.includes("builtin:mock");
  const showOllama = !hiddenBuiltins.includes("builtin:ollama");
  const hasKeyring = sessionModels.some((m) => m.storage_mode === "keyring");
  const totalVisibleModels = (showMock ? 1 : 0) + (showOllama ? 1 : 0) + sessionModels.length;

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
          <span
            title="Secrets stay in OS Keyring or server RAM; never stored in browser."
            className="p2a-badge-success inline-flex shrink-0 items-center gap-0.5 rounded-full border px-1.5 py-0.5 text-[9px] font-semibold"
          >
            <ShieldCheck className="h-2.5 w-2.5" />
            {hasKeyring ? "OS Keyring" : "RAM-Only"}
          </span>
        </div>
        {onClose ? (
          <button
            type="button"
            onClick={onClose}
            aria-label="Close AI Architect panel"
            title="Close AI panel"
            className="shrink-0 rounded-lg p-1 text-[var(--p2a-text-muted)] transition hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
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
                <button
                  type="button"
                  data-testid="restore-builtin-models-btn"
                  disabled={busy}
                  onClick={handleRestoreBuiltinsClick}
                  className="p2a-btn-accent inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-[10px] font-semibold transition hover:opacity-85 disabled:opacity-40"
                >
                  <RotateCcw className="h-2.5 w-2.5" />
                  Restore built-ins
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
                <p className="text-[11px] leading-relaxed">
                  No active models. Add a custom model below or restore built-ins.
                </p>
                {onRestoreBuiltins ? (
                  <button
                    type="button"
                    data-testid="empty-restore-builtin-models-btn"
                    disabled={busy}
                    onClick={handleRestoreBuiltinsClick}
                    className="p2a-btn-accent mt-2 inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-[11px] font-semibold transition hover:opacity-85 disabled:opacity-40"
                  >
                    <RotateCcw className="h-3 w-3" />
                    Restore built-ins
                  </button>
                ) : null}
              </div>
            ) : null}

            {showMock ? (
              <BuiltinModelCard
                testId="model-card-builtin-mock"
                deleteTestId="delete-model-builtin-mock"
                title="Mock (Offline)"
                subtitle="Deterministic offline engine · zero network"
                deleteAriaLabel="Delete Mock (Offline)"
                deleteTitle="Remove Mock (Offline) from list"
                isSelected={selectedModelKey === "builtin:mock"}
                busy={busy}
                onSelect={() => onSelectModelKey("builtin:mock")}
                onDelete={() => handleHideBuiltinCard("builtin:mock", "Mock (Offline)")}
              />
            ) : null}

            {showOllama ? (
              <BuiltinModelCard
                testId="model-card-builtin-ollama"
                deleteTestId="delete-model-builtin-ollama"
                title="Ollama (Local — llama3.1:8b)"
                subtitle="http://127.0.0.1:11434"
                subtitleMono
                deleteAriaLabel="Delete Ollama (Local — llama3.1:8b)"
                deleteTitle="Remove Ollama from list"
                isSelected={selectedModelKey === "builtin:ollama"}
                busy={busy}
                onSelect={() => onSelectModelKey("builtin:ollama")}
                onDelete={() =>
                  handleHideBuiltinCard("builtin:ollama", "Ollama (Local — llama3.1:8b)")
                }
              />
            ) : null}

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
          onSaveModel={onSaveModel}
          onTestModel={onTestModel}
        />
      </div>
    </div>
  );
};

export default AiModelsSidebar;

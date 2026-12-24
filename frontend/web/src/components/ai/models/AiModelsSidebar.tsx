import React, { useState } from "react";

import { IcoChevron, IcoLoader, IcoSliders, IcoTrash, IcoX } from "../../SvgIcon";

import type {
  ByokTestResult,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../../api/types";
import { AddModelForm } from "./AddModelForm";
import { SessionModelCard } from "./ModelCard";
import { errText } from "./providerPresets";

export interface AiModelsSidebarProps {
  sessionModels: SessionModelProfile[];
  selectedModelKey: string;
  busy?: boolean;
  onSelectModelKey: (key: string) => void;
  onSaveModel: (input: SaveSessionModelInput) => Promise<SessionModelProfile>;
  onDeleteModel: (id: string) => Promise<void>;
  onTestModel: (input: TestSessionModelInput) => Promise<ByokTestResult>;
  layout?: "sidebar" | "modal";
  onBack?: () => void;
  onClose?: () => void;
}

export const AiModelsSidebar: React.FC<AiModelsSidebarProps> = ({
  sessionModels,
  selectedModelKey,
  busy = false,
  onSelectModelKey,
  onSaveModel,
  onDeleteModel,
  onTestModel,
  layout = "sidebar",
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

  const isModal = layout === "modal";

  const configuredModelsSection = (
    <section aria-label="Configured Models" className="p2a-s2">
      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <h2 className="p2a-xs font-semibold p2a-muted uppercase">
          Configured Models ({sessionModels.length})
        </h2>
        <div className="flex items-center gap-1.5">
          {sessionModels.length > 1 ? (
            <button
              type="button"
              data-testid="clear-custom-models-btn"
              disabled={clearingCustom || busy}
              onClick={() => void handleClearCustomModels()}
              className="p2a-btn-card p2a-hdng p2a-sub px-1.5 py-0.5 p2a-xs"
            >
              {clearingCustom ? <IcoLoader className="h-2.5 w-2.5 animate-spin" /> : <IcoTrash className="h-2.5 w-2.5" />}
              Clear custom
            </button>
          ) : null}
          {sessionModels.length === 1 ? (
            <span className="p2a-xs p2a-muted">Click to activate</span>
          ) : null}
        </div>
      </div>

      <div className="p2a-s1">
        {sessionModels.length === 0 ? (
          <div
            data-testid="configured-models-empty"
            className="rounded-lg border border-dashed p2a-bdr-st p2a-bg-s p-4 text-center p2a-sub"
          >
            <p className="p2a-sm font-medium p2a-txt">No models configured yet.</p>
            <p className="mt-1 p2a-xs p2a-muted">
              Add a provider and API key on the left to start using AI Architect.
            </p>
          </div>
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
            onDismissTestResult={() => setCardTestResults((prev) => { const next = { ...prev }; delete next[profile.id]; return next; })}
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
  );

  const addModelSection = (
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
  );

  return (
    <div
      data-testid="ai-models-sidebar"
      className="p2a-panel flex min-h-0 flex-1 flex-col overflow-hidden text-xs"
    >
      <div className={`flex shrink-0 items-center justify-between gap-1.5 border-b p2a-bdr p2a-bg-h ${isModal ? "px-4 py-3" : "px-3 py-2"}`}>
        <div className="flex min-w-0 items-center gap-1.5">
          {onBack ? (
            <button type="button" data-testid="ai-models-back-btn" onClick={onBack} aria-label="Back to AI Architect" title="Back to AI Architect" className="p2a-card p2a-ib shrink-0 px-2 py-1 p2a-sm">
              <IcoChevron className="h-3 w-3" style={{ transform: "rotate(90deg)" }} />
              <span>Back</span>
            </button>
          ) : null}
          <IcoSliders className="h-3.5 w-3.5 shrink-0 p2a-sub" />
          <span className="truncate text-sm font-semibold p2a-txt">
            {isModal ? "AI Models & API Keys" : "AI Models"}
          </span>
        </div>
        {onClose ? (
          <button
            type="button"
            data-testid="ai-models-close-btn"
            onClick={onClose}
            aria-label={isModal ? "Close AI Models & API Keys" : "Close AI Architect panel"}
            className="p2a-close shrink-0 rounded-lg"
          >
            <IcoX className="h-3.5 w-3.5" />
          </button>
        ) : null}
      </div>

      {isModal ? (
        <div className="grid min-h-0 flex-1 grid-cols-1 gap-4 overflow-y-auto p-4 md:grid-cols-2 md:overflow-hidden">
          <div className="md:min-h-0 md:overflow-y-auto md:pr-1">{addModelSection}</div>
          <div className="p2a-s2 md:min-h-0 md:overflow-y-auto md:pr-1">{configuredModelsSection}</div>
        </div>
      ) : (
        <div className="p2a-s3 min-h-0 flex-1 overflow-y-auto p-3">
          {configuredModelsSection}
          {addModelSection}
        </div>
      )}
    </div>
  );
};

export default AiModelsSidebar;

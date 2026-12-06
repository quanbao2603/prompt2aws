import React, { useEffect, useState } from "react";
import { Eye, EyeOff, Loader2, Plus, Zap } from "lucide-react";

import type {
  ByokTestResult,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../api/types";
import { TestResultBanner } from "./ModelCard";
import { formatProtocolBadge, PROVIDER_PRESETS } from "./providerPresets";
import { ProviderPresetPicker } from "./ProviderPresetPicker";

interface AddModelFormProps {
  busy: boolean;
  editingProfile?: SessionModelProfile | null;
  replaceKeyInitially?: boolean;
  externalMessage: { kind: "ok" | "err"; text: string } | null;
  onStatusMessage: (msg: { kind: "ok" | "err"; text: string } | null) => void;
  onCancelEdit?: () => void;
  onDeleteKey?: () => Promise<void>;
  onSaveModel: (input: SaveSessionModelInput) => Promise<SessionModelProfile>;
  onTestModel: (input: TestSessionModelInput) => Promise<ByokTestResult>;
}

export const AddModelForm: React.FC<AddModelFormProps> = ({
  busy,
  editingProfile = null,
  replaceKeyInitially = false,
  externalMessage,
  onStatusMessage,
  onCancelEdit,
  onDeleteKey,
  onSaveModel,
  onTestModel
}) => {
  const defaultPreset = PROVIDER_PRESETS[0];
  const [selectedPresetLabel, setSelectedPresetLabel] = useState(defaultPreset.label);
  const [modelId, setModelId] = useState(defaultPreset.defaultModel);
  const [apiKey, setApiKey] = useState("");
  const [replaceKeyMode, setReplaceKeyMode] = useState(false);
  const [showApiKey, setShowApiKey] = useState(false);
  const [baseUrl, setBaseUrl] = useState(defaultPreset.defaultBaseUrl);
  const [saving, setSaving] = useState(false);
  const [testingForm, setTestingForm] = useState(false);
  const [formTestResult, setFormTestResult] = useState<ByokTestResult | null>(null);

  useEffect(() => {
    if (editingProfile) {
      const matched =
        PROVIDER_PRESETS.find((p) => p.label === editingProfile.provider_preset) ??
        PROVIDER_PRESETS.find((p) => p.protocol === editingProfile.protocol) ??
        defaultPreset;
      setSelectedPresetLabel(matched.label);
      setModelId(editingProfile.model_id);
      setBaseUrl(editingProfile.base_url ?? "");
      setApiKey("");
      setShowApiKey(false);
      setReplaceKeyMode(replaceKeyInitially || !editingProfile.has_api_key);
      setFormTestResult(null);
    } else {
      setReplaceKeyMode(false);
      setApiKey("");
      setShowApiKey(false);
    }
  }, [editingProfile, replaceKeyInitially, defaultPreset]);

  const activePreset = PROVIDER_PRESETS.find((p) => p.label === selectedPresetLabel) ?? defaultPreset;

  const isOllama = activePreset.protocol === "ollama";

  const handlePresetChange = (nextLabel: string) => {
    setSelectedPresetLabel(nextLabel);
    const preset = PROVIDER_PRESETS.find((p) => p.label === nextLabel);
    if (preset) {
      setModelId(preset.defaultModel);
      setBaseUrl(preset.defaultBaseUrl);
    }
    setFormTestResult(null);
    onStatusMessage(null);
  };

  const handleFormTest = async () => {
    setTestingForm(true);
    setFormTestResult(null);
    onStatusMessage(null);
    try {
      const res = await onTestModel({
        ...(editingProfile && !replaceKeyMode ? { profile_id: editingProfile.id } : {}),
        protocol: activePreset.protocol,
        model_id: modelId.trim() || undefined,
        api_key: apiKey.trim() || undefined,
        base_url: baseUrl.trim() || undefined
      });
      setFormTestResult(res);
    } catch (err) {
      setFormTestResult({
        provider: activePreset.protocol,
        ok: false,
        status: "error",
        message: err instanceof Error ? err.message : String(err),
        latency_ms: 0
      });
    } finally {
      setTestingForm(false);
    }
  };

  const handleFormSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmedModel = modelId.trim();
    if (!trimmedModel) {
      onStatusMessage({ kind: "err", text: "Model ID is required." });
      return;
    }
    setSaving(true);
    onStatusMessage(null);
    try {
      const payload: SaveSessionModelInput = {
        ...(editingProfile ? { id: editingProfile.id } : {}),
        provider_preset: activePreset.label,
        protocol: activePreset.protocol,
        model_id: trimmedModel,
        ...(!editingProfile
          ? { api_key: isOllama ? null : apiKey.trim() || null }
          : !isOllama && replaceKeyMode && apiKey.trim()
            ? { api_key: apiKey.trim() }
            : {}),
        base_url: baseUrl.trim() || null
      };
      const saved = await onSaveModel(payload);
      setApiKey("");
      setShowApiKey(false);
      setReplaceKeyMode(false);
      setFormTestResult(null);
      if (editingProfile) onCancelEdit?.();
      onStatusMessage({
        kind: "ok",
        text: `${editingProfile ? "Updated" : "Added"} "${saved.model_id}" (${saved.storage_mode === "keyring" ? "OS Keyring" : "server RAM"}).`
      });
    } catch (err) {
      onStatusMessage({
        kind: "err",
        text: err instanceof Error ? err.message : String(err)
      });
    } finally {
      setSaving(false);
    }
  };

  const handleDeleteKeyInForm = async () => {
    if (!onDeleteKey) return;
    setSaving(true);
    try {
      await onDeleteKey();
      setApiKey("");
      setReplaceKeyMode(true);
    } finally {
      setSaving(false);
    }
  };

  const lblCls = "mb-1 block text-[11px] font-medium text-[var(--p2a-text-secondary)]";
  const inpCls = "p2a-input w-full rounded-lg border px-2.5 py-1.5";

  return (
    <section aria-label={editingProfile ? "Edit Model" : "Add Model"} className="p2a-card rounded-xl border p-3 shadow-xs">
      <div className="mb-2.5 flex items-center justify-between">
        <h2 className="flex items-center gap-1.5 text-xs font-semibold text-[var(--p2a-text)]">
          <Plus className="h-3.5 w-3.5 text-[#FF9900]" />
          {editingProfile ? `Edit Model (${editingProfile.model_id})` : "Add Model"}
        </h2>
        <div className="flex items-center gap-1">
          <span className="rounded-md bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[9px] font-medium text-[var(--p2a-text-secondary)]">
            {formatProtocolBadge(activePreset.protocol)}
          </span>
          {editingProfile && onCancelEdit ? (
            <button type="button" data-testid="model-form-cancel-edit" onClick={onCancelEdit} className="p2a-card rounded border px-1.5 py-0.5 text-[10px]">Cancel</button>
          ) : null}
        </div>
      </div>

      <form onSubmit={(e) => void handleFormSubmit(e)} className="space-y-2.5">
        <ProviderPresetPicker value={selectedPresetLabel} onChange={handlePresetChange} />
        <div>
          <label htmlFor="p2a-model-id" className={lblCls}>Model ID</label>
          <input id="p2a-model-id" aria-label="Model ID" data-testid="model-id-input" type="text" value={modelId} onChange={(e) => setModelId(e.target.value)} placeholder={activePreset.modelPlaceholder} className={`${inpCls} font-mono text-[11px]`} />
        </div>
        <div>
          <label htmlFor="p2a-model-api-key" className="mb-1 flex items-center justify-between text-[11px] font-medium text-[var(--p2a-text-secondary)]">
            <span>API Key</span>
            <span className="text-[10px] font-normal text-[var(--p2a-text-muted)]">{isOllama ? "Optional (local)" : "Never stored in browser"}</span>
          </label>
          {editingProfile?.has_api_key && !replaceKeyMode && !isOllama ? (
            <div data-testid="model-form-stored-key-row" className="flex items-center justify-between gap-1.5 rounded-lg border border-[var(--p2a-border)] bg-[var(--p2a-surface-subtle)] px-2.5 py-1.5 text-[11px]">
              <span className="font-medium text-[var(--p2a-success-text)]">Stored key preserved</span>
              <div className="flex items-center gap-1">
                <button type="button" data-testid="model-form-replace-key-btn" onClick={() => setReplaceKeyMode(true)} className="p2a-card rounded border px-1.5 py-0.5 text-[10px] font-medium">Replace Key</button>
                <button type="button" data-testid="model-form-delete-key-btn" disabled={saving || busy} onClick={() => void handleDeleteKeyInForm()} className="p2a-btn-danger rounded border px-1.5 py-0.5 text-[10px] font-medium">Delete Key</button>
              </div>
            </div>
          ) : (
            <div className="relative">
              <input
                id="p2a-model-api-key" aria-label="API Key" data-testid="model-apikey-input"
                type={showApiKey && !isOllama ? "text" : "password"} autoComplete="off" disabled={isOllama}
                value={isOllama ? "" : apiKey} onChange={(e) => setApiKey(e.target.value)}
                placeholder={isOllama ? "Not required" : "Paste API key"}
                className="p2a-input w-full rounded-lg border py-1.5 pr-8 pl-2.5 text-xs disabled:opacity-50"
              />
              {!isOllama ? (
                <button type="button" aria-label={showApiKey ? "Hide secret" : "Reveal secret"} onClick={() => setShowApiKey((v) => !v)} className="absolute top-1/2 right-1.5 -translate-y-1/2 rounded p-1 text-[var(--p2a-text-muted)]">
                  {showApiKey ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                </button>
              ) : null}
            </div>
          )}
        </div>
        <div>
          <label htmlFor="p2a-model-base-url" className={lblCls}>Base URL</label>
          <input id="p2a-model-base-url" aria-label="Base URL" data-testid="model-baseurl-input" type="url" value={baseUrl} onChange={(e) => setBaseUrl(e.target.value)} placeholder={activePreset.baseUrlPlaceholder} className={`${inpCls} font-mono text-[10px]`} />
          <p className="mt-1 text-[10px] text-[var(--p2a-text-muted)]">{activePreset.baseUrlHint}</p>
        </div>
        <div className="flex items-center gap-1.5 pt-1">
          <button type="button" data-testid="model-form-test" disabled={testingForm || saving || busy} onClick={() => void handleFormTest()} className="p2a-btn-accent inline-flex items-center gap-1 rounded-lg border px-2.5 py-1.5 text-[11px] font-semibold disabled:opacity-40">
            {testingForm ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Zap className="h-3.5 w-3.5" />} Test
          </button>
          <button type="submit" data-testid="model-form-submit" disabled={saving || busy || !modelId.trim()} className="flex flex-1 items-center justify-center gap-1 rounded-lg bg-gradient-to-r from-[#FF9900] to-amber-500 px-3 py-1.5 text-[11px] font-semibold text-slate-950 disabled:opacity-40">
            {saving ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Plus className="h-3.5 w-3.5" />} {editingProfile ? "Save Changes" : "Add Model"}
          </button>
        </div>

        {formTestResult ? <TestResultBanner result={formTestResult} testId="model-form-test-result" /> : null}

        {externalMessage ? (
          <p
            data-testid="model-form-message"
            className={`text-[10px] font-medium ${
              externalMessage.kind === "ok"
                ? "text-[var(--p2a-success-text)]"
                : "text-[var(--p2a-danger-text)]"
            }`}
          >
            {externalMessage.text}
          </p>
        ) : null}
      </form>
    </section>
  );
};

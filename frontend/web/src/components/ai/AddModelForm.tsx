import React, { useMemo, useState } from "react";
import { CheckCircle2, Eye, EyeOff, Loader2, Plus, XCircle, Zap } from "lucide-react";

import type {
  ByokTestResult,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../api/types";
import { formatProtocolBadge, PROVIDER_PRESETS } from "./providerPresets";
import { ProviderPresetPicker } from "./ProviderPresetPicker";

interface AddModelFormProps {
  busy: boolean;
  externalMessage: { kind: "ok" | "err"; text: string } | null;
  onStatusMessage: (msg: { kind: "ok" | "err"; text: string } | null) => void;
  onSaveModel: (input: SaveSessionModelInput) => Promise<SessionModelProfile>;
  onTestModel: (input: TestSessionModelInput) => Promise<ByokTestResult>;
}

export const AddModelForm: React.FC<AddModelFormProps> = ({
  busy,
  externalMessage,
  onStatusMessage,
  onSaveModel,
  onTestModel
}) => {
  const defaultPreset = PROVIDER_PRESETS[0];
  const [selectedPresetLabel, setSelectedPresetLabel] = useState(defaultPreset.label);
  const [modelId, setModelId] = useState(defaultPreset.defaultModel);
  const [apiKey, setApiKey] = useState("");
  const [showApiKey, setShowApiKey] = useState(false);
  const [baseUrl, setBaseUrl] = useState(defaultPreset.defaultBaseUrl);
  const [saving, setSaving] = useState(false);
  const [testingForm, setTestingForm] = useState(false);
  const [formTestResult, setFormTestResult] = useState<ByokTestResult | null>(null);

  const activePreset = useMemo(
    () => PROVIDER_PRESETS.find((p) => p.label === selectedPresetLabel) ?? defaultPreset,
    [selectedPresetLabel, defaultPreset]
  );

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
      const saved = await onSaveModel({
        provider_preset: activePreset.label,
        protocol: activePreset.protocol,
        model_id: trimmedModel,
        api_key: isOllama ? null : apiKey.trim() || null,
        base_url: baseUrl.trim() || null
      });
      setApiKey("");
      setShowApiKey(false);
      setFormTestResult(null);
      onStatusMessage({
        kind: "ok",
        text: `Added "${saved.model_id}" (${saved.provider_preset}) in server RAM.`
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

  return (
    <section aria-label="Add Model" className="p2a-card rounded-xl border p-3 shadow-xs">
      <div className="mb-2.5 flex items-center justify-between">
        <h2 className="flex items-center gap-1.5 text-xs font-semibold text-[var(--p2a-text)]">
          <Plus className="h-3.5 w-3.5 text-[#FF9900]" />
          Add Model
        </h2>
        <span className="rounded-md bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[9px] font-medium text-[var(--p2a-text-secondary)]">
          {formatProtocolBadge(activePreset.protocol)}
        </span>
      </div>

      <form onSubmit={(e) => void handleFormSubmit(e)} className="space-y-2.5">
        <ProviderPresetPicker value={selectedPresetLabel} onChange={handlePresetChange} />

        <div>
          <label
            htmlFor="p2a-model-id"
            className="mb-1 block text-[11px] font-medium text-[var(--p2a-text-secondary)]"
          >
            Model ID
          </label>
          <input
            id="p2a-model-id"
            aria-label="Model ID"
            data-testid="model-id-input"
            type="text"
            value={modelId}
            onChange={(e) => setModelId(e.target.value)}
            placeholder={activePreset.modelPlaceholder}
            className="p2a-input w-full rounded-lg border px-2.5 py-1.5 font-mono text-[11px]"
          />
        </div>

        <div>
          <label
            htmlFor="p2a-model-api-key"
            className="mb-1 flex items-center justify-between text-[11px] font-medium text-[var(--p2a-text-secondary)]"
          >
            <span>API Key</span>
            <span className="text-[10px] font-normal text-[var(--p2a-text-muted)]">
              {isOllama ? "Optional (local)" : "RAM-only · never saved to disk"}
            </span>
          </label>
          <div className="relative">
            <input
              id="p2a-model-api-key"
              aria-label="API Key"
              data-testid="model-apikey-input"
              type={showApiKey && !isOllama ? "text" : "password"}
              autoComplete="off"
              disabled={isOllama}
              value={isOllama ? "" : apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder={
                isOllama ? "Not required for local Ollama" : "Paste API key (RAM-only)"
              }
              className="p2a-input w-full rounded-lg border py-1.5 pr-8 pl-2.5 text-xs disabled:opacity-50"
            />
            {!isOllama ? (
              <button
                type="button"
                aria-label={showApiKey ? "Hide secret" : "Reveal secret"}
                title={showApiKey ? "Hide secret" : "Reveal secret"}
                onClick={() => setShowApiKey((v) => !v)}
                className="absolute top-1/2 right-1.5 -translate-y-1/2 rounded p-1 text-[var(--p2a-text-muted)] transition hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
              >
                {showApiKey ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
              </button>
            ) : null}
          </div>
        </div>

        <div>
          <label
            htmlFor="p2a-model-base-url"
            className="mb-1 block text-[11px] font-medium text-[var(--p2a-text-secondary)]"
          >
            Base URL
          </label>
          <input
            id="p2a-model-base-url"
            aria-label="Base URL"
            data-testid="model-baseurl-input"
            type="url"
            value={baseUrl}
            onChange={(e) => setBaseUrl(e.target.value)}
            placeholder={activePreset.baseUrlPlaceholder}
            className="p2a-input w-full rounded-lg border px-2.5 py-1.5 font-mono text-[10px]"
          />
          <p className="mt-1 text-[10px] text-[var(--p2a-text-muted)]">{activePreset.baseUrlHint}</p>
        </div>

        <div className="flex items-center gap-1.5 pt-1">
          <button
            type="button"
            data-testid="model-form-test"
            disabled={testingForm || saving || busy}
            onClick={() => void handleFormTest()}
            className="p2a-btn-accent inline-flex items-center justify-center gap-1 rounded-lg border px-2.5 py-1.5 text-[11px] font-semibold transition hover:opacity-85 disabled:opacity-40"
          >
            {testingForm ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Zap className="h-3.5 w-3.5" />
            )}
            Test
          </button>
          <button
            type="submit"
            data-testid="model-form-submit"
            disabled={saving || busy || !modelId.trim()}
            className="flex flex-1 items-center justify-center gap-1 rounded-lg bg-gradient-to-r from-[#FF9900] to-amber-500 px-3 py-1.5 text-[11px] font-semibold text-slate-950 shadow-xs transition hover:from-amber-400 hover:to-[#FF9900] disabled:cursor-not-allowed disabled:opacity-40"
          >
            {saving ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Plus className="h-3.5 w-3.5" />
            )}
            Add Model
          </button>
        </div>

        {formTestResult ? (
          <div
            data-testid="model-form-test-result"
            className={`flex items-center justify-between gap-1.5 rounded-lg border px-2.5 py-1.5 text-[10px] font-medium ${
              formTestResult.ok ? "p2a-badge-success" : "p2a-badge-danger"
            }`}
          >
            <span className="inline-flex min-w-0 items-center gap-1 truncate">
              {formTestResult.ok ? (
                <CheckCircle2 className="h-3 w-3 shrink-0" />
              ) : (
                <XCircle className="h-3 w-3 shrink-0" />
              )}
              <span className="truncate">
                {formTestResult.status}: {formTestResult.message}
              </span>
            </span>
            <span className="shrink-0 font-mono">{formTestResult.latency_ms}ms</span>
          </div>
        ) : null}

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

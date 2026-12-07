import React, { useEffect, useState } from "react";

import { IcoEye, IcoLoader, IcoPlus, IcoSparkles } from "../SvgIcon";

import type {
  ByokTestResult,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../api/types";
import { TestResultBanner } from "./ModelCard";
import { errText, formatProtocolBadge, PROVIDER_PRESETS } from "./providerPresets";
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
      setFormTestResult(await onTestModel({
        ...(editingProfile && !replaceKeyMode ? { profile_id: editingProfile.id } : {}),
        protocol: activePreset.protocol,
        model_id: modelId.trim() || undefined,
        api_key: apiKey.trim() || undefined,
        base_url: baseUrl.trim() || undefined
      }));
    } catch (err) {
      setFormTestResult({ provider: activePreset.protocol, ok: false, status: "error", message: errText(err), latency_ms: 0 });
    } finally {
      setTestingForm(false);
    }
  };

  const handleFormSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmedModel = modelId.trim();
    if (!trimmedModel) return onStatusMessage({ kind: "err", text: "Model ID is required." });
    setSaving(true);
    onStatusMessage(null);
    try {
      const saved = await onSaveModel({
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
      });
      setApiKey("");
      setShowApiKey(false);
      setReplaceKeyMode(false);
      setFormTestResult(null);
      if (editingProfile) onCancelEdit?.();
      onStatusMessage({ kind: "ok", text: `${editingProfile ? "Updated" : "Added"} "${saved.model_id}" (${saved.storage_mode === "keyring" ? "OS Keyring" : "server RAM"}).` });
    } catch (err) {
      onStatusMessage({ kind: "err", text: errText(err) });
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

  const lblCls = "p2a-lbl mb-1";
  const inpCls = "p2a-input w-full rounded-lg border px-2 py-1.5";

  return (
    <section aria-label={editingProfile ? "Edit Model" : "Add Model"} className="p2a-card rounded-lg border p-3">
      <div className="mb-2 flex items-center justify-between">
        <h2 className="flex items-center gap-1.5 text-xs font-semibold p2a-txt">
          <IcoPlus className="h-3.5 w-3.5 p2a-aws" />
          {editingProfile ? `Edit Model (${editingProfile.model_id})` : "Add Model"}
        </h2>
        <div className="flex items-center gap-1">
          <span className="rounded-md p2a-bg-ch px-1.5 py-0.5 font-mono p2a-xs font-medium p2a-sub">
            {formatProtocolBadge(activePreset.protocol)}
          </span>
          {editingProfile && onCancelEdit ? (
            <button type="button" data-testid="model-form-cancel-edit" onClick={onCancelEdit} className="p2a-card rounded border px-1.5 py-0.5 p2a-xs">Cancel</button>
          ) : null}
        </div>
      </div>

      <form onSubmit={(e) => void handleFormSubmit(e)} className="p2a-s2">
        <ProviderPresetPicker value={selectedPresetLabel} onChange={handlePresetChange} />
        <div>
          <label htmlFor="p2a-model-id" className={lblCls}>Model ID</label>
          <input id="p2a-model-id" aria-label="Model ID" data-testid="model-id-input" type="text" value={modelId} onChange={(e) => setModelId(e.target.value)} placeholder={activePreset.modelPlaceholder} className={`${inpCls} font-mono p2a-sm`} />
        </div>
        <div>
          <label htmlFor="p2a-model-api-key" className="mb-1 flex items-center justify-between p2a-sm font-medium p2a-sub">
            <span>API Key</span>
            <span className="p2a-xs font-normal p2a-muted">{isOllama ? "Optional (local)" : "Never stored in browser"}</span>
          </label>
          {editingProfile?.has_api_key && !replaceKeyMode && !isOllama ? (
            <div data-testid="model-form-stored-key-row" className="flex items-center justify-between gap-1.5 rounded-lg border p2a-bdr p2a-bg-s px-2 py-1.5 p2a-sm">
              <span className="font-medium p2a-tok">Stored key preserved</span>
              <div className="flex items-center gap-1">
                <button type="button" data-testid="model-form-replace-key-btn" onClick={() => setReplaceKeyMode(true)} className="p2a-card rounded border px-1.5 py-0.5 p2a-xs">Replace Key</button>
                <button type="button" data-testid="model-form-delete-key-btn" disabled={saving || busy} onClick={() => void handleDeleteKeyInForm()} className="p2a-btn-danger p2a-ib px-1.5 py-0.5 p2a-xs">Delete Key</button>
              </div>
            </div>
          ) : (
            <div className="relative">
              <input id="p2a-model-api-key" aria-label="API Key" data-testid="model-apikey-input" type={showApiKey && !isOllama ? "text" : "password"} autoComplete="off" disabled={isOllama} value={isOllama ? "" : apiKey} onChange={(e) => setApiKey(e.target.value)} placeholder={isOllama ? "Not required" : "Paste API key"} className={`${inpCls} pr-8 text-xs disabled:opacity-40`} />
              {!isOllama ? <button type="button" aria-label={showApiKey ? "Hide secret" : "Reveal secret"} onClick={() => setShowApiKey((v) => !v)} className="absolute top-1/2 right-1.5 -translate-y-1/2 p-1 p2a-muted"><IcoEye className={`h-3.5 w-3.5${showApiKey ? " opacity-50" : ""}`} /></button> : null}
            </div>
          )}
        </div>
        <div>
          <label htmlFor="p2a-model-base-url" className={lblCls}>Base URL</label>
          <input id="p2a-model-base-url" aria-label="Base URL" data-testid="model-baseurl-input" type="url" value={baseUrl} onChange={(e) => setBaseUrl(e.target.value)} placeholder={activePreset.baseUrlPlaceholder} className={`${inpCls} font-mono p2a-xs`} />
          <p className="mt-1 p2a-xs p2a-muted">{activePreset.baseUrlHint}</p>
        </div>
        <div className="flex items-center gap-1.5 pt-1">
          <button type="button" data-testid="model-form-test" disabled={testingForm || saving || busy} onClick={() => void handleFormTest()} className="p2a-btn-accent p2a-ib px-2.5 py-1.5 p2a-sm">
            {testingForm ? <IcoLoader className="h-3.5 w-3.5 animate-spin" /> : <IcoSparkles className="h-3.5 w-3.5" />} Test
          </button>
          <button type="submit" data-testid="model-form-submit" disabled={saving || busy || !modelId.trim()} className="p2a-btn-amber flex-1 py-1.5 p2a-sm">
            {saving ? <IcoLoader className="h-3.5 w-3.5 animate-spin" /> : <IcoPlus className="h-3.5 w-3.5" />} {editingProfile ? "Save Changes" : "Add Model"}
          </button>
        </div>

        {formTestResult ? <TestResultBanner result={formTestResult} testId="model-form-test-result" /> : null}
        {externalMessage ? <p data-testid="model-form-message" className={`p2a-xs font-medium ${externalMessage.kind === "ok" ? "p2a-tok" : "p2a-terr"}`}>{externalMessage.text}</p> : null}
      </form>
    </section>
  );
};

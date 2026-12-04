import React, { useMemo, useState } from "react";
import {
  ArrowLeft,
  CheckCircle2,
  Cpu,
  Eye,
  EyeOff,
  KeyRound,
  Loader2,
  Plus,
  RotateCcw,
  ShieldCheck,
  Trash2,
  X,
  XCircle,
  Zap
} from "lucide-react";

import type {
  ByokTestResult,
  ModelProtocol,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput,
  ThemePreset
} from "../api/types";

export interface AiModelsSidebarProps {
  theme?: ThemePreset;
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

interface ProviderPreset {
  group: "Popular" | "Custom";
  label: string;
  protocol: ModelProtocol;
  defaultModel: string;
  modelPlaceholder: string;
  defaultBaseUrl: string;
  baseUrlPlaceholder: string;
  baseUrlHint: string;
  requiresKey: boolean;
}

const PROVIDER_PRESETS: readonly ProviderPreset[] = [
  {
    group: "Popular",
    label: "OpenAI",
    protocol: "openai",
    defaultModel: "gpt-4.1-mini",
    modelPlaceholder: "gpt-4.1-mini",
    defaultBaseUrl: "https://api.openai.com/v1/chat/completions",
    baseUrlPlaceholder: "https://api.openai.com/v1/chat/completions",
    baseUrlHint: "Official OpenAI endpoint (HTTPS)",
    requiresKey: true
  },
  {
    group: "Popular",
    label: "Google",
    protocol: "gemini",
    defaultModel: "gemini-2.5-flash",
    modelPlaceholder: "gemini-2.5-flash",
    defaultBaseUrl: "https://generativelanguage.googleapis.com",
    baseUrlPlaceholder: "https://generativelanguage.googleapis.com",
    baseUrlHint: "Google Gemini Generative Language API",
    requiresKey: true
  },
  {
    group: "Popular",
    label: "OpenRouter",
    protocol: "openai_compatible",
    defaultModel: "anthropic/claude-3.7-sonnet",
    modelPlaceholder: "anthropic/claude-3.7-sonnet",
    defaultBaseUrl: "https://openrouter.ai/api/v1/chat/completions",
    baseUrlPlaceholder: "https://openrouter.ai/api/v1/chat/completions",
    baseUrlHint: "OpenRouter OpenAI-compatible gateway",
    requiresKey: true
  },
  {
    group: "Popular",
    label: "DeepSeek",
    protocol: "openai_compatible",
    defaultModel: "deepseek-chat",
    modelPlaceholder: "deepseek-chat",
    defaultBaseUrl: "https://api.deepseek.com/v1/chat/completions",
    baseUrlPlaceholder: "https://api.deepseek.com/v1/chat/completions",
    baseUrlHint: "DeepSeek OpenAI-compatible API",
    requiresKey: true
  },
  {
    group: "Popular",
    label: "Kimi",
    protocol: "openai_compatible",
    defaultModel: "kimi-k2-0711-preview",
    modelPlaceholder: "kimi-k2-0711-preview",
    defaultBaseUrl: "https://api.moonshot.ai/v1/chat/completions",
    baseUrlPlaceholder: "https://api.moonshot.ai/v1/chat/completions",
    baseUrlHint: "Moonshot Kimi OpenAI-compatible API",
    requiresKey: true
  },
  {
    group: "Popular",
    label: "MiniMax - International",
    protocol: "openai_compatible",
    defaultModel: "MiniMax-M1",
    modelPlaceholder: "MiniMax-M1",
    defaultBaseUrl: "https://api.minimax.io/v1/chat/completions",
    baseUrlPlaceholder: "https://api.minimax.io/v1/chat/completions",
    baseUrlHint: "MiniMax International OpenAI-compatible API",
    requiresKey: true
  },
  {
    group: "Popular",
    label: "MiniMax - China",
    protocol: "openai_compatible",
    defaultModel: "MiniMax-M1",
    modelPlaceholder: "MiniMax-M1",
    defaultBaseUrl: "https://api.minimaxi.com/v1/chat/completions",
    baseUrlPlaceholder: "https://api.minimaxi.com/v1/chat/completions",
    baseUrlHint: "MiniMax China OpenAI-compatible API",
    requiresKey: true
  },
  {
    group: "Popular",
    label: "Groq",
    protocol: "openai_compatible",
    defaultModel: "llama-3.3-70b-versatile",
    modelPlaceholder: "llama-3.3-70b-versatile",
    defaultBaseUrl: "https://api.groq.com/openai/v1/chat/completions",
    baseUrlPlaceholder: "https://api.groq.com/openai/v1/chat/completions",
    baseUrlHint: "Groq LPU OpenAI-compatible endpoint",
    requiresKey: true
  },
  {
    group: "Popular",
    label: "Ollama (Local)",
    protocol: "ollama",
    defaultModel: "llama3.1:8b",
    modelPlaceholder: "llama3.1:8b",
    defaultBaseUrl: "http://127.0.0.1:11434/api/chat",
    baseUrlPlaceholder: "http://127.0.0.1:11434/api/chat",
    baseUrlHint: "Local loopback Ollama server (no API key needed)",
    requiresKey: false
  },
  {
    group: "Popular",
    label: "AWS Bedrock",
    protocol: "bedrock",
    defaultModel: "anthropic.claude-3-7-sonnet-20250219-v1:0",
    modelPlaceholder: "anthropic.claude-3-7-sonnet-20250219-v1:0",
    defaultBaseUrl: "",
    baseUrlPlaceholder: "Optional regional endpoint",
    baseUrlHint: "AWS Bedrock runtime model ID",
    requiresKey: true
  },
  {
    group: "Custom",
    label: "OpenAI Compatible",
    protocol: "openai_compatible",
    defaultModel: "",
    modelPlaceholder: "e.g. deepseek-chat, gpt-4.1-mini",
    defaultBaseUrl: "",
    baseUrlPlaceholder: "https://api.example.com/v1/chat/completions",
    baseUrlHint: "Auto-normalizes /v1/chat/completions · HTTPS (or localhost)",
    requiresKey: false
  },
  {
    group: "Custom",
    label: "Anthropic Compatible",
    protocol: "anthropic_compatible",
    defaultModel: "claude-3-7-sonnet-20250219",
    modelPlaceholder: "claude-3-7-sonnet-20250219",
    defaultBaseUrl: "https://api.anthropic.com/v1/messages",
    baseUrlPlaceholder: "https://api.anthropic.com/v1/messages",
    baseUrlHint: "Auto-normalizes /v1/messages · x-api-key + Vision supported",
    requiresKey: true
  }
];

const POPULAR_PRESETS = PROVIDER_PRESETS.filter((p) => p.group === "Popular");
const CUSTOM_PRESETS = PROVIDER_PRESETS.filter((p) => p.group === "Custom");

function formatProtocolBadge(protocol: ModelProtocol): string {
  switch (protocol) {
    case "openai_compatible":
      return "OpenAI Compat";
    case "anthropic_compatible":
      return "Anthropic Compat";
    case "openai":
      return "OpenAI";
    case "gemini":
      return "Gemini";
    case "bedrock":
      return "Bedrock";
    case "ollama":
      return "Ollama";
    case "mock":
      return "Mock";
    default:
      return protocol;
  }
}

export const AiModelsSidebar: React.FC<AiModelsSidebarProps> = ({
  theme = "system",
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
  const isLight = theme === "light";
  const defaultPreset = PROVIDER_PRESETS[0];
  const [selectedPresetLabel, setSelectedPresetLabel] = useState<string>(defaultPreset.label);
  const [modelId, setModelId] = useState<string>(defaultPreset.defaultModel);
  const [apiKey, setApiKey] = useState<string>("");
  const [showApiKey, setShowApiKey] = useState(false);
  const [baseUrl, setBaseUrl] = useState<string>(defaultPreset.defaultBaseUrl);

  const [saving, setSaving] = useState(false);
  const [testingForm, setTestingForm] = useState(false);
  const [formTestResult, setFormTestResult] = useState<ByokTestResult | null>(null);
  const [formMessage, setFormMessage] = useState<{ kind: "ok" | "err"; text: string } | null>(null);

  const [testingCardId, setTestingCardId] = useState<string | null>(null);
  const [deletingCardId, setDeletingCardId] = useState<string | null>(null);
  const [clearingCustom, setClearingCustom] = useState(false);
  const [cardTestResults, setCardTestResults] = useState<Record<string, ByokTestResult>>({});

  const activePreset = useMemo(
    () => PROVIDER_PRESETS.find((p) => p.label === selectedPresetLabel) ?? defaultPreset,
    [selectedPresetLabel, defaultPreset]
  );

  const handlePresetChange = (nextLabel: string) => {
    setSelectedPresetLabel(nextLabel);
    const preset = PROVIDER_PRESETS.find((p) => p.label === nextLabel);
    if (preset) {
      setModelId(preset.defaultModel);
      setBaseUrl(preset.defaultBaseUrl);
    }
    setFormTestResult(null);
    setFormMessage(null);
  };

  const handleFormTest = async () => {
    setTestingForm(true);
    setFormTestResult(null);
    setFormMessage(null);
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
      setFormMessage({ kind: "err", text: "Model ID is required." });
      return;
    }
    setSaving(true);
    setFormMessage(null);
    try {
      const saved = await onSaveModel({
        provider_preset: activePreset.label,
        protocol: activePreset.protocol,
        model_id: trimmedModel,
        api_key: activePreset.protocol === "ollama" ? null : apiKey.trim() || null,
        base_url: baseUrl.trim() || null
      });
      setApiKey("");
      setShowApiKey(false);
      setFormTestResult(null);
      setFormMessage({
        kind: "ok",
        text: `Added "${saved.model_id}" (${saved.provider_preset}) in server RAM.`
      });
    } catch (err) {
      setFormMessage({
        kind: "err",
        text: err instanceof Error ? err.message : String(err)
      });
    } finally {
      setSaving(false);
    }
  };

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

  const handleDeleteCard = async (profile: SessionModelProfile) => {
    setDeletingCardId(profile.id);
    try {
      await onDeleteModel(profile.id);
      setCardTestResults((prev) => {
        const next = { ...prev };
        delete next[profile.id];
        return next;
      });
      setFormMessage({
        kind: "ok",
        text: `Removed "${profile.model_id}" and wiped its RAM key.`
      });
    } catch (err) {
      setFormMessage({
        kind: "err",
        text: err instanceof Error ? err.message : String(err)
      });
    } finally {
      setDeletingCardId(null);
    }
  };

  const handleHideBuiltinCard = (key: string, label: string) => {
    onHideBuiltin?.(key);
    setFormMessage({
      kind: "ok",
      text: `Removed "${label}" from configured models.`
    });
  };

  const handleRestoreBuiltinsClick = () => {
    onRestoreBuiltins?.();
    setFormMessage({
      kind: "ok",
      text: "Restored built-in models."
    });
  };

  const handleClearCustomModels = async () => {
    if (sessionModels.length === 0) return;
    setClearingCustom(true);
    const targets = [...sessionModels];
    let removedCount = 0;
    try {
      for (const profile of targets) {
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
      setFormMessage({
        kind: "err",
        text: err instanceof Error ? err.message : String(err)
      });
    } finally {
      setClearingCustom(false);
    }
  };

  const showMock = !hiddenBuiltins.includes("builtin:mock");
  const showOllama = !hiddenBuiltins.includes("builtin:ollama");
  const visibleBuiltinsCount = (showMock ? 1 : 0) + (showOllama ? 1 : 0);
  const totalVisibleModels = visibleBuiltinsCount + sessionModels.length;

  const deleteButtonClass = isLight
    ? "border-rose-200 bg-rose-50/70 text-rose-600 hover:bg-rose-100"
    : "border-rose-400/35 bg-rose-500/10 text-rose-300 hover:bg-rose-500/20";

  const isOllama = activePreset.protocol === "ollama";

  const inputBaseClass = isLight
    ? "w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-slate-900 placeholder:text-slate-400 focus:border-[#FF9900] focus:outline-none"
    : "w-full rounded-lg border border-slate-700/80 bg-[#091121] px-2.5 py-1.5 text-slate-100 placeholder:text-slate-500 focus:border-[#FF9900] focus:outline-none";

  const optionClass = isLight
    ? "bg-white text-slate-900"
    : "bg-[#0d182d] text-slate-100";

  const optgroupClass = isLight
    ? "bg-slate-50 text-slate-600"
    : "bg-[#091121] text-slate-400";

  return (
    <div
      data-testid="ai-models-sidebar"
      className={`flex min-h-0 flex-1 flex-col overflow-hidden text-xs ${
        isLight ? "bg-slate-50/75 text-slate-800" : "bg-[#0d182d] text-slate-100"
      }`}
    >
      {/* Header */}
      <div
        className={`flex shrink-0 items-center justify-between gap-1.5 border-b px-3 py-2.5 ${
          isLight
            ? "border-slate-200/90 bg-white/95"
            : "border-slate-700/75 bg-[#0a1426]/95"
        }`}
      >
        <div className="flex min-w-0 items-center gap-1.5">
          {onBack ? (
            <button
              type="button"
              data-testid="ai-models-back-btn"
              onClick={onBack}
              aria-label="Back to AI Architect"
              title="Back to AI Architect"
              className={`inline-flex shrink-0 items-center gap-1 rounded-lg border px-2 py-1 text-[11px] font-semibold transition ${
                isLight
                  ? "border-slate-200 bg-slate-50 text-slate-700 hover:border-[#FF9900] hover:bg-amber-50 hover:text-slate-900"
                  : "border-slate-700/80 bg-[#111f38] text-slate-200 hover:border-[#FF9900]/70 hover:bg-slate-800 hover:text-white"
              }`}
            >
              <ArrowLeft className="h-3 w-3" />
              <span>Back</span>
            </button>
          ) : null}
          <Cpu className="h-3.5 w-3.5 shrink-0 text-[#FF9900]" />
          <span
            className={`truncate text-[13px] font-semibold tracking-tight ${
              isLight ? "text-slate-900" : "text-white"
            }`}
          >
            AI Models
          </span>
          <span
            title="API keys exist strictly in server RAM; never stored in browser or disk."
            className={`inline-flex shrink-0 items-center gap-0.5 rounded-full px-1.5 py-0.5 text-[9px] font-semibold ring-1 ${
              isLight
                ? "bg-emerald-50 text-emerald-700 ring-emerald-200/80"
                : "bg-emerald-500/15 text-emerald-300 ring-emerald-400/35"
            }`}
          >
            <ShieldCheck className="h-2.5 w-2.5" />
            RAM-Only
          </span>
        </div>
        {onClose ? (
          <button
            type="button"
            onClick={onClose}
            aria-label="Close AI Architect panel"
            title="Close AI panel"
            className={`shrink-0 rounded-lg p-1 transition ${
              isLight
                ? "text-slate-400 hover:bg-slate-100 hover:text-slate-700"
                : "text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            }`}
          >
            <X className="h-3.5 w-3.5" />
          </button>
        ) : null}
      </div>

      <div className="min-h-0 flex-1 space-y-3.5 overflow-y-auto p-3.5">
        {/* Section A — Configured Models */}
        <section aria-label="Configured Models" className="space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-1.5">
            <h2
              className={`text-[10px] font-semibold tracking-wider uppercase ${
                isLight ? "text-slate-500" : "text-slate-400"
              }`}
            >
              Configured Models ({totalVisibleModels})
            </h2>
            <div className="flex items-center gap-1.5">
              {hiddenBuiltins.length > 0 && onRestoreBuiltins ? (
                <button
                  type="button"
                  data-testid="restore-builtin-models-btn"
                  disabled={busy}
                  onClick={handleRestoreBuiltinsClick}
                  className={`inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-[10px] font-semibold transition disabled:opacity-40 ${
                    isLight
                      ? "border-amber-300 bg-amber-50 text-amber-900 hover:bg-amber-100"
                      : "border-amber-400/40 bg-amber-500/15 text-amber-200 hover:bg-amber-500/25"
                  }`}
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
                  className={`inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-[10px] font-semibold transition disabled:opacity-40 ${deleteButtonClass}`}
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
                <span className={`text-[10px] ${isLight ? "text-slate-400" : "text-slate-500"}`}>
                  Click to activate
                </span>
              ) : null}
            </div>
          </div>

          <div className="space-y-1.5">
            {totalVisibleModels === 0 ? (
              <div
                data-testid="configured-models-empty"
                className={`rounded-xl border border-dashed p-3 text-center ${
                  isLight
                    ? "border-slate-300 bg-white/80 text-slate-600"
                    : "border-slate-700 bg-[#0a1426]/80 text-slate-300"
                }`}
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
                    className={`mt-2 inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-[11px] font-semibold transition disabled:opacity-40 ${
                      isLight
                        ? "border-amber-300 bg-amber-50 text-amber-900 hover:bg-amber-100"
                        : "border-amber-400/40 bg-amber-500/15 text-amber-200 hover:bg-amber-500/25"
                    }`}
                  >
                    <RotateCcw className="h-3 w-3" />
                    Restore built-ins
                  </button>
                ) : null}
              </div>
            ) : null}

            {/* Built-in: Mock (Offline) */}
            {showMock ? (
              <div
                data-testid="model-card-builtin-mock"
                className={`flex w-full items-center justify-between gap-1.5 rounded-xl border px-3 py-2.5 transition ${
                  selectedModelKey === "builtin:mock"
                    ? isLight
                      ? "border-[#FF9900] bg-amber-50/75 ring-1 ring-[#FF9900]/40"
                      : "border-[#FF9900]/80 bg-amber-500/10 ring-1 ring-[#FF9900]/40 shadow-[0_0_16px_rgba(255,153,0,0.08)]"
                    : isLight
                      ? "border-slate-200 bg-white hover:border-slate-300"
                      : "border-slate-700/75 bg-[#111f38] hover:border-slate-600"
                }`}
              >
                <button
                  type="button"
                  onClick={() => onSelectModelKey("builtin:mock")}
                  className="min-w-0 flex-1 text-left"
                >
                  <div className="flex items-center gap-1.5">
                    <span
                      className={`truncate font-semibold ${
                        isLight ? "text-slate-900" : "text-white"
                      }`}
                    >
                      Mock (Offline)
                    </span>
                    <span
                      className={`rounded px-1.5 py-0.5 text-[9px] font-medium ${
                        isLight
                          ? "bg-slate-100 text-slate-600"
                          : "bg-slate-800 text-slate-300"
                      }`}
                    >
                      Built-in
                    </span>
                  </div>
                  <div
                    className={`mt-0.5 truncate text-[10px] ${
                      isLight ? "text-slate-500" : "text-slate-400"
                    }`}
                  >
                    Deterministic offline engine · zero network
                  </div>
                </button>
                <div className="flex shrink-0 items-center gap-1.5">
                  {selectedModelKey === "builtin:mock" ? (
                    <span
                      className={`shrink-0 rounded-full px-2 py-0.5 text-[9px] font-bold ${
                        isLight
                          ? "bg-amber-100 text-amber-800"
                          : "bg-amber-500/20 text-amber-300 ring-1 ring-amber-400/35"
                      }`}
                    >
                      Active
                    </span>
                  ) : null}
                  <button
                    type="button"
                    data-testid="delete-model-builtin-mock"
                    aria-label="Delete Mock (Offline)"
                    title="Remove Mock (Offline) from list"
                    disabled={busy}
                    onClick={() => handleHideBuiltinCard("builtin:mock", "Mock (Offline)")}
                    className={`rounded-lg border p-1 transition disabled:opacity-40 ${deleteButtonClass}`}
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              </div>
            ) : null}

            {/* Built-in: Ollama (Local) */}
            {showOllama ? (
              <div
                data-testid="model-card-builtin-ollama"
                className={`flex w-full items-center justify-between gap-1.5 rounded-xl border px-3 py-2.5 transition ${
                  selectedModelKey === "builtin:ollama"
                    ? isLight
                      ? "border-[#FF9900] bg-amber-50/75 ring-1 ring-[#FF9900]/40"
                      : "border-[#FF9900]/80 bg-amber-500/10 ring-1 ring-[#FF9900]/40 shadow-[0_0_16px_rgba(255,153,0,0.08)]"
                    : isLight
                      ? "border-slate-200 bg-white hover:border-slate-300"
                      : "border-slate-700/75 bg-[#111f38] hover:border-slate-600"
                }`}
              >
                <button
                  type="button"
                  onClick={() => onSelectModelKey("builtin:ollama")}
                  className="min-w-0 flex-1 text-left"
                >
                  <div className="flex items-center gap-1.5">
                    <span
                      className={`truncate font-semibold ${
                        isLight ? "text-slate-900" : "text-white"
                      }`}
                    >
                      Ollama (Local — llama3.1:8b)
                    </span>
                    <span
                      className={`rounded px-1.5 py-0.5 text-[9px] font-medium ${
                        isLight
                          ? "bg-slate-100 text-slate-600"
                          : "bg-slate-800 text-slate-300"
                      }`}
                    >
                      Built-in
                    </span>
                  </div>
                  <div
                    className={`mt-0.5 truncate font-mono text-[10px] ${
                      isLight ? "text-slate-500" : "text-slate-400"
                    }`}
                  >
                    http://127.0.0.1:11434
                  </div>
                </button>
                <div className="flex shrink-0 items-center gap-1.5">
                  {selectedModelKey === "builtin:ollama" ? (
                    <span
                      className={`shrink-0 rounded-full px-2 py-0.5 text-[9px] font-bold ${
                        isLight
                          ? "bg-amber-100 text-amber-800"
                          : "bg-amber-500/20 text-amber-300 ring-1 ring-amber-400/35"
                      }`}
                    >
                      Active
                    </span>
                  ) : null}
                  <button
                    type="button"
                    data-testid="delete-model-builtin-ollama"
                    aria-label="Delete Ollama (Local — llama3.1:8b)"
                    title="Remove Ollama from list"
                    disabled={busy}
                    onClick={() =>
                      handleHideBuiltinCard("builtin:ollama", "Ollama (Local — llama3.1:8b)")
                    }
                    className={`rounded-lg border p-1 transition disabled:opacity-40 ${deleteButtonClass}`}
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              </div>
            ) : null}

            {/* User-added Session Models */}
            {sessionModels.map((profile) => {
              const profileKey = `profile:${profile.id}`;
              const isSelected = selectedModelKey === profileKey;
              const testRes = cardTestResults[profile.id];
              const isTesting = testingCardId === profile.id;
              const isDeleting = deletingCardId === profile.id;

              return (
                <div
                  key={profile.id}
                  data-testid={`session-model-${profile.id}`}
                  className={`rounded-xl border p-2.5 transition ${
                    isSelected
                      ? isLight
                        ? "border-[#FF9900] bg-amber-50/65 ring-1 ring-[#FF9900]/40"
                        : "border-[#FF9900]/80 bg-amber-500/10 ring-1 ring-[#FF9900]/40 shadow-[0_0_16px_rgba(255,153,0,0.08)]"
                      : isLight
                        ? "border-slate-200 bg-white hover:border-slate-300"
                        : "border-slate-700/75 bg-[#111f38] hover:border-slate-600"
                  }`}
                >
                  <div className="flex items-start justify-between gap-1.5">
                    <button
                      type="button"
                      onClick={() => onSelectModelKey(profileKey)}
                      className="min-w-0 flex-1 text-left"
                    >
                      <div className="flex items-center gap-1.5">
                        <span
                          className={`truncate font-mono text-[11px] font-semibold ${
                            isLight ? "text-slate-900" : "text-white"
                          }`}
                        >
                          {profile.model_id}
                        </span>
                        {isSelected ? (
                          <span
                            className={`shrink-0 rounded-full px-1.5 py-0.5 text-[9px] font-bold ${
                              isLight
                                ? "bg-amber-100 text-amber-800"
                                : "bg-amber-500/20 text-amber-300 ring-1 ring-amber-400/35"
                            }`}
                          >
                            Active
                          </span>
                        ) : null}
                      </div>
                      <div className="mt-1 flex flex-wrap items-center gap-1 text-[10px]">
                        <span
                          className={`rounded px-1.5 py-0.5 font-medium ${
                            isLight
                              ? "bg-slate-100 text-slate-700"
                              : "bg-slate-800 text-slate-200"
                          }`}
                        >
                          {profile.provider_preset}
                        </span>
                        <span
                          className={`rounded px-1.5 py-0.5 font-medium ${
                            isLight
                              ? "bg-indigo-50 text-indigo-700"
                              : "bg-indigo-500/20 text-indigo-300"
                          }`}
                        >
                          {formatProtocolBadge(profile.protocol)}
                        </span>
                        {profile.has_api_key ? (
                          <span
                            className={`inline-flex items-center gap-0.5 font-medium ${
                              isLight ? "text-emerald-700" : "text-emerald-300"
                            }`}
                          >
                            <KeyRound className="h-2.5 w-2.5" /> Key set
                          </span>
                        ) : null}
                      </div>
                      {profile.base_url ? (
                        <div
                          className={`mt-1 truncate font-mono text-[9px] ${
                            isLight ? "text-slate-400" : "text-slate-400"
                          }`}
                        >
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
                        onClick={() => void handleTestCard(profile)}
                        className={`inline-flex items-center gap-0.5 rounded-lg border px-2 py-1 text-[10px] font-semibold transition disabled:opacity-40 ${
                          isLight
                            ? "border-amber-300 bg-amber-50 text-amber-900 hover:bg-amber-100"
                            : "border-amber-400/40 bg-amber-500/15 text-amber-200 hover:bg-amber-500/25"
                        }`}
                      >
                        {isTesting ? (
                          <Loader2 className="h-3 w-3 animate-spin" />
                        ) : (
                          <Zap className="h-3 w-3" />
                        )}
                        Test
                      </button>
                      <button
                        type="button"
                        data-testid={`delete-model-${profile.id}`}
                        aria-label={`Delete ${profile.model_id}`}
                        title="Remove model & wipe RAM key"
                        disabled={isDeleting || clearingCustom || busy}
                        onClick={() => void handleDeleteCard(profile)}
                        className={`rounded-lg border p-1 transition disabled:opacity-40 ${deleteButtonClass}`}
                      >
                        {isDeleting ? (
                          <Loader2 className="h-3 w-3 animate-spin" />
                        ) : (
                          <Trash2 className="h-3 w-3" />
                        )}
                      </button>
                    </div>
                  </div>

                  {testRes ? (
                    <div
                      data-testid={`model-card-test-result-${profile.id}`}
                      className={`mt-2 flex items-center justify-between gap-1 rounded-lg px-2 py-1 text-[10px] font-medium ${
                        testRes.ok
                          ? isLight
                            ? "bg-emerald-50 text-emerald-800"
                            : "bg-emerald-500/15 text-emerald-200 ring-1 ring-emerald-400/30"
                          : isLight
                            ? "bg-rose-50 text-rose-800"
                            : "bg-rose-500/15 text-rose-200 ring-1 ring-rose-400/30"
                      }`}
                    >
                      <span className="inline-flex min-w-0 items-center gap-1 truncate">
                        {testRes.ok ? (
                          <CheckCircle2 className="h-3 w-3 shrink-0" />
                        ) : (
                          <XCircle className="h-3 w-3 shrink-0" />
                        )}
                        <span className="truncate">
                          {testRes.status}: {testRes.message}
                        </span>
                      </span>
                      <span className="shrink-0 font-mono">{testRes.latency_ms}ms</span>
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        </section>

        {/* Section B — Add Model Form (Qoder-style 4 clean fields) */}
        <section
          aria-label="Add Model"
          className={`rounded-xl border p-3 shadow-xs ${
            isLight
              ? "border-slate-200 bg-white"
              : "border-slate-700/75 bg-[#111f38]"
          }`}
        >
          <div className="mb-2.5 flex items-center justify-between">
            <h2
              className={`flex items-center gap-1.5 text-xs font-semibold ${
                isLight ? "text-slate-900" : "text-white"
              }`}
            >
              <Plus className="h-3.5 w-3.5 text-[#FF9900]" />
              Add Model
            </h2>
            <span
              className={`rounded-md px-1.5 py-0.5 font-mono text-[9px] font-medium ${
                isLight
                  ? "bg-slate-100 text-slate-600"
                  : "bg-[#091121] text-slate-300 ring-1 ring-slate-700/70"
              }`}
            >
              {formatProtocolBadge(activePreset.protocol)}
            </span>
          </div>

          <form onSubmit={(e) => void handleFormSubmit(e)} className="space-y-2.5">
            {/* 1. Provider */}
            <div>
              <label
                htmlFor="p2a-model-provider"
                className={`mb-1 block text-[11px] font-medium ${
                  isLight ? "text-slate-700" : "text-slate-300"
                }`}
              >
                Provider
              </label>
              <select
                id="p2a-model-provider"
                aria-label="Provider"
                data-testid="model-provider-select"
                value={selectedPresetLabel}
                onChange={(e) => handlePresetChange(e.target.value)}
                className={`${inputBaseClass} text-xs`}
              >
                <optgroup label="Popular" className={optgroupClass}>
                  {POPULAR_PRESETS.map((preset) => (
                    <option key={preset.label} value={preset.label} className={optionClass}>
                      {preset.label}
                    </option>
                  ))}
                </optgroup>
                <optgroup label="Custom" className={optgroupClass}>
                  {CUSTOM_PRESETS.map((preset) => (
                    <option key={preset.label} value={preset.label} className={optionClass}>
                      {preset.label}
                    </option>
                  ))}
                </optgroup>
              </select>
            </div>

            {/* 2. Model ID */}
            <div>
              <label
                htmlFor="p2a-model-id"
                className={`mb-1 block text-[11px] font-medium ${
                  isLight ? "text-slate-700" : "text-slate-300"
                }`}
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
                className={`${inputBaseClass} font-mono text-[11px]`}
              />
            </div>

            {/* 3. API Key (RAM-only) */}
            <div>
              <label
                htmlFor="p2a-model-api-key"
                className={`mb-1 flex items-center justify-between text-[11px] font-medium ${
                  isLight ? "text-slate-700" : "text-slate-300"
                }`}
              >
                <span>API Key</span>
                <span
                  className={`text-[10px] font-normal ${
                    isLight ? "text-slate-400" : "text-slate-400"
                  }`}
                >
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
                  className={`${inputBaseClass} pr-8 text-xs ${
                    isLight
                      ? "disabled:bg-slate-100 disabled:text-slate-400"
                      : "disabled:bg-[#070e1c] disabled:text-slate-500"
                  }`}
                />
                {!isOllama ? (
                  <button
                    type="button"
                    aria-label={showApiKey ? "Hide secret" : "Reveal secret"}
                    title={showApiKey ? "Hide secret" : "Reveal secret"}
                    onClick={() => setShowApiKey((v) => !v)}
                    className={`absolute top-1/2 right-1.5 -translate-y-1/2 rounded p-1 transition ${
                      isLight
                        ? "text-slate-400 hover:bg-slate-100 hover:text-slate-700"
                        : "text-slate-400 hover:bg-slate-800 hover:text-slate-100"
                    }`}
                  >
                    {showApiKey ? (
                      <EyeOff className="h-3.5 w-3.5" />
                    ) : (
                      <Eye className="h-3.5 w-3.5" />
                    )}
                  </button>
                ) : null}
              </div>
            </div>

            {/* 4. Base URL */}
            <div>
              <label
                htmlFor="p2a-model-base-url"
                className={`mb-1 block text-[11px] font-medium ${
                  isLight ? "text-slate-700" : "text-slate-300"
                }`}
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
                className={`${inputBaseClass} font-mono text-[10px]`}
              />
              <p
                className={`mt-1 text-[10px] ${
                  isLight ? "text-slate-400" : "text-slate-400"
                }`}
              >
                {activePreset.baseUrlHint}
              </p>
            </div>

            {/* Action row: Test + Add Model */}
            <div className="flex items-center gap-1.5 pt-1">
              <button
                type="button"
                data-testid="model-form-test"
                disabled={testingForm || saving || busy}
                onClick={() => void handleFormTest()}
                className={`inline-flex items-center justify-center gap-1 rounded-lg border px-2.5 py-1.5 text-[11px] font-semibold transition disabled:opacity-40 ${
                  isLight
                    ? "border-amber-300 bg-amber-50 text-amber-900 hover:bg-amber-100"
                    : "border-amber-400/40 bg-amber-500/15 text-amber-200 hover:bg-amber-500/25"
                }`}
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
                className={`flex items-center justify-between gap-1.5 rounded-lg px-2.5 py-1.5 text-[10px] font-medium ${
                  formTestResult.ok
                    ? isLight
                      ? "bg-emerald-50 text-emerald-800"
                      : "bg-emerald-500/15 text-emerald-200 ring-1 ring-emerald-400/30"
                    : isLight
                      ? "bg-rose-50 text-rose-800"
                      : "bg-rose-500/15 text-rose-200 ring-1 ring-rose-400/30"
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

            {formMessage ? (
              <p
                data-testid="model-form-message"
                className={`text-[10px] font-medium ${
                  formMessage.kind === "ok"
                    ? isLight
                      ? "text-emerald-700"
                      : "text-emerald-300"
                    : isLight
                      ? "text-rose-700"
                      : "text-rose-300"
                }`}
              >
                {formMessage.text}
              </p>
            ) : null}
          </form>
        </section>
      </div>
    </div>
  );
};

export default AiModelsSidebar;

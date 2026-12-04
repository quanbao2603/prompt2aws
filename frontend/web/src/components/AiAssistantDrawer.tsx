import React, { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Eye,
  EyeOff,
  ImagePlus,
  KeyRound,
  Loader2,
  ShieldCheck,
  Sparkles,
  Target,
  X,
  XCircle,
  Zap
} from "lucide-react";

import type {
  AiImageAttachment,
  AiProgressEvent,
  AiProposalDto,
  ByokProvider,
  ByokStatusMap,
  ByokTestResult
} from "../api/types";

export type AiMode = "patch" | "generate";

export interface AiAssistantDrawerProps {
  hasActiveDoc: boolean;
  mode: AiMode;
  byokStatus: ByokStatusMap;
  proposal: AiProposalDto | null;
  visualPreviewActive?: boolean;
  selected?: { type: "node" | "container"; id: string } | null;
  progressEvents?: AiProgressEvent[];
  busy: boolean;
  onModeChange: (mode: AiMode) => void;
  onToggleVisualPreview?: (show: boolean) => void;
  onRunProposal: (opts: {
    mode: AiMode;
    prompt: string;
    provider: string;
    model?: string;
    title?: string;
    requestId?: string;
    image?: AiImageAttachment | null;
  }) => void;
  onApproveCommit: () => void;
  onDiscardProposal: () => void;
  onSaveByok: (
    provider: ByokProvider,
    key: string | null,
    baseUrl?: string | null
  ) => Promise<void>;
  onTestByok?: (provider: string, model?: string) => Promise<ByokTestResult>;
  onClose?: () => void;
}

interface AttachedImageState {
  attachment: AiImageAttachment;
  previewUrl: string;
  fileName: string;
  sizeBytes: number;
}

interface ChatEntry {
  id: string;
  role: "user" | "assistant";
  mode?: AiMode;
  provider?: string;
  text: string;
  imageName?: string;
  ok?: boolean;
}

const MAX_IMAGE_BYTES = 4 * 1024 * 1024;
const ALLOWED_IMAGE_MIMES = new Set<AiImageAttachment["mime_type"]>([
  "image/png",
  "image/jpeg",
  "image/webp"
]);

const MODEL_PRESETS: Record<string, readonly string[]> = {
  gemini: ["gemini-2.5-flash", "gemini-2.5-pro"],
  openai: ["gpt-4.1-mini", "gpt-4.1", "gpt-4o-mini"],
  bedrock: ["anthropic.claude-3-7-sonnet-20250219-v1:0", "amazon.nova-pro-v1:0"],
  ollama: ["llama3.1:8b", "qwen2.5-coder:7b"],
  openai_compatible: [
    "anthropic/claude-3.7-sonnet",
    "deepseek-chat",
    "llama-3.3-70b-versatile"
  ]
};

const COMPAT_ENDPOINTS = [
  { label: "OpenRouter", url: "https://openrouter.ai/api/v1/chat/completions" },
  { label: "DeepSeek", url: "https://api.deepseek.com/v1/chat/completions" },
  { label: "Groq", url: "https://api.groq.com/openai/v1/chat/completions" }
] as const;

const GENERATE_TEMPLATES = [
  {
    label: "3-Tier HA Web",
    title: "3-Tier HA Web App",
    prompt:
      "Design a 3-tier high-availability web architecture inside AWS Cloud and a Production VPC with Public Subnet (ALB), Private App Subnet (ECS Fargate), Private Data Subnet (Multi-AZ RDS PostgreSQL + ElastiCache Redis), plus CloudFront, WAF, and S3 static assets."
  },
  {
    label: "Serverless API",
    title: "Serverless AWS API",
    prompt:
      "Design a serverless API inside AWS Cloud with CloudFront, API Gateway, AWS Lambda handlers, DynamoDB table, Cognito auth, and S3 bucket."
  },
  {
    label: "Event-Driven EDA",
    title: "Event-Driven Microservices",
    prompt:
      "Design an event-driven architecture inside AWS Cloud with API Gateway, EventBridge bus, SQS queue, SNS topic, Lambda workers, DynamoDB, and S3 event archive."
  },
  {
    label: "Data Lake",
    title: "AWS Serverless Data Lake",
    prompt:
      "Design an AWS serverless data lake inside AWS Cloud with Kinesis Data Streams, S3 raw and curated buckets, AWS Glue ETL, Amazon Athena, and QuickSight."
  }
] as const;

const PATCH_TEMPLATES = [
  {
    label: "Add CloudFront + WAF",
    prompt: "Add Amazon CloudFront CDN and AWS WAF in front of the public ingress tier."
  },
  {
    label: "Add Multi-AZ RDS",
    prompt:
      "Add a Multi-AZ Amazon RDS PostgreSQL database in a private data subnet and connect the compute tier to it."
  },
  {
    label: "Add SQS + Worker",
    prompt:
      "Add an Amazon SQS queue and an async AWS Lambda worker to decouple background processing."
  },
  {
    label: "Add Redis Cache",
    prompt:
      "Add an Amazon ElastiCache Redis cluster in the private subnet and connect the application tier."
  }
] as const;

const STATUS_PROVIDERS = [
  "mock",
  "ollama",
  "openai",
  "gemini",
  "bedrock",
  "openai_compatible"
] as const;

function resolveImageMime(file: File): AiImageAttachment["mime_type"] | null {
  const raw = file.type.toLowerCase();
  if (raw === "image/jpg") return "image/jpeg";
  if (ALLOWED_IMAGE_MIMES.has(raw as AiImageAttachment["mime_type"])) {
    return raw as AiImageAttachment["mime_type"];
  }
  const lower = file.name.toLowerCase();
  if (lower.endsWith(".png")) return "image/png";
  if (lower.endsWith(".jpg") || lower.endsWith(".jpeg")) return "image/jpeg";
  if (lower.endsWith(".webp")) return "image/webp";
  return null;
}

function formatProgressText(ev: AiProgressEvent): string {
  if (ev.message && ev.message.trim()) return ev.message;
  switch (ev.stage) {
    case "calling_provider":
      return `Calling ${ev.provider}...`;
    case "parsing":
      return "Parsing semantic patch...";
    case "validating":
      return "Validating AWS scopes...";
    case "self_healing":
      return `Self-healing round ${ev.round}/${ev.max_rounds}...`;
    case "rendering_preview":
      return "Rendering preview...";
    case "ready":
      return "Preview ready for approval";
    case "failed":
      return "AI proposal failed";
    default:
      return ev.stage;
  }
}

export const AiAssistantDrawer: React.FC<AiAssistantDrawerProps> = ({
  hasActiveDoc,
  mode,
  byokStatus,
  proposal,
  visualPreviewActive = false,
  selected = null,
  progressEvents = [],
  busy,
  onModeChange,
  onToggleVisualPreview,
  onRunProposal,
  onApproveCommit,
  onDiscardProposal,
  onSaveByok,
  onTestByok,
  onClose
}) => {
  const [provider, setProvider] = useState("mock");
  const [model, setModel] = useState("");
  const [title, setTitle] = useState("Production AWS Architecture");
  const [prompt, setPrompt] = useState(
    "Add CloudFront CDN in front of ALB and enable Multi-AZ RDS"
  );
  const [showByok, setShowByok] = useState(false);
  const [byokProvider, setByokProvider] = useState<ByokProvider>("openai");
  const [byokInput, setByokInput] = useState("");
  const [byokBaseUrl, setByokBaseUrl] = useState(
    byokStatus.openai_compatible_base_url ?? ""
  );
  const [byokMessage, setByokMessage] = useState<{ kind: "ok" | "err"; text: string } | null>(
    null
  );
  const [testingByok, setTestingByok] = useState(false);
  const [byokTestResult, setByokTestResult] = useState<ByokTestResult | null>(null);

  const [attachedImage, setAttachedImage] = useState<AttachedImageState | null>(null);
  const [imageError, setImageError] = useState<string | null>(null);
  const [isDraggingImage, setIsDraggingImage] = useState(false);
  const imageInputRef = useRef<HTMLInputElement | null>(null);

  const [chatHistory, setChatHistory] = useState<ChatEntry[]>([]);
  const lastProposalIdRef = useRef<string | null>(null);

  useEffect(() => {
    if (!hasActiveDoc && mode === "patch") {
      onModeChange("generate");
    } else if (hasActiveDoc && mode === "generate" && !proposal) {
      onModeChange("patch");
    }
    // Only auto-adjust mode when active doc presence flips.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hasActiveDoc]);

  useEffect(() => {
    setByokBaseUrl(byokStatus.openai_compatible_base_url ?? "");
  }, [byokStatus.openai_compatible_base_url]);

  useEffect(() => {
    if (!proposal || proposal.proposal_id === lastProposalIdRef.current) return;
    lastProposalIdRef.current = proposal.proposal_id;
    const summary =
      proposal.diff?.patch_summary ??
      proposal.diff?.summary ??
      `Proposal ${proposal.status}`;
    const counts: string[] = [];
    if (proposal.diff?.added_nodes?.length) {
      counts.push(`+${proposal.diff.added_nodes.length} nodes`);
    }
    if (proposal.diff?.added_containers?.length) {
      counts.push(`+${proposal.diff.added_containers.length} containers`);
    }
    if (proposal.diff?.added_edges?.length) {
      counts.push(`+${proposal.diff.added_edges.length} edges`);
    }
    const detail = counts.length > 0 ? ` (${counts.join(", ")})` : "";
    const ok =
      proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval";
    setChatHistory((prev) => [
      ...prev,
      {
        id: `a-${proposal.proposal_id}`,
        role: "assistant",
        provider: proposal.provenance.provider_id,
        text: `${summary}${detail} · ${proposal.rounds_used}r`,
        ok
      }
    ]);
  }, [proposal]);

  const handleImageFile = (file: File | null | undefined) => {
    setImageError(null);
    if (!file) return;
    const mime = resolveImageMime(file);
    if (!mime) {
      setImageError("Unsupported format. Use PNG, JPEG, or WebP.");
      return;
    }
    if (file.size > MAX_IMAGE_BYTES) {
      setImageError("Image exceeds 4 MiB limit.");
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const commaIdx = result.indexOf(",");
      const base64 = commaIdx >= 0 ? result.slice(commaIdx + 1) : result;
      if (!base64) {
        setImageError("Failed to read image data.");
        return;
      }
      setAttachedImage({
        attachment: { mime_type: mime, base64_data: base64 },
        previewUrl: result,
        fileName: file.name,
        sizeBytes: file.size
      });
    };
    reader.onerror = () => setImageError("Failed to read image file.");
    reader.readAsDataURL(file);
  };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const effectivePrompt =
      prompt.trim() ||
      (attachedImage
        ? "Reconstruct this AWS architecture diagram faithfully into AWS services, containers, and edges."
        : "");
    if (!effectivePrompt) return;
    const requestId = `web-ai-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    setChatHistory((prev) => [
      ...prev,
      {
        id: `u-${requestId}`,
        role: "user",
        mode,
        provider,
        text: effectivePrompt,
        imageName: attachedImage?.fileName
      }
    ]);
    onRunProposal({
      mode,
      prompt: effectivePrompt,
      provider,
      model: model.trim() || undefined,
      title: mode === "generate" ? title.trim() || undefined : undefined,
      requestId,
      image: attachedImage?.attachment ?? null
    });
  };

  const handleByokSave = async (clear: boolean) => {
    setByokMessage(null);
    setByokTestResult(null);
    try {
      if (byokProvider === "openai_compatible") {
        await onSaveByok(
          byokProvider,
          clear ? null : byokInput.trim(),
          clear ? null : byokBaseUrl.trim() || null
        );
        if (clear) setByokBaseUrl("");
      } else {
        await onSaveByok(byokProvider, clear ? null : byokInput.trim());
      }
      setByokInput("");
      setByokMessage({
        kind: "ok",
        text: clear
          ? `Cleared ${byokProvider} session key.`
          : `Loaded ${byokProvider} key into server RAM.`
      });
    } catch (err) {
      setByokMessage({
        kind: "err",
        text: err instanceof Error ? err.message : String(err)
      });
    }
  };

  const handleByokTest = async () => {
    if (!onTestByok) return;
    setTestingByok(true);
    setByokTestResult(null);
    setByokMessage(null);
    try {
      const testModel = byokProvider === provider ? model.trim() || undefined : undefined;
      const res = await onTestByok(byokProvider, testModel);
      setByokTestResult(res);
    } catch (err) {
      setByokTestResult({
        provider: byokProvider,
        ok: false,
        status: "error",
        message: err instanceof Error ? err.message : String(err),
        latency_ms: 0
      });
    } finally {
      setTestingByok(false);
    }
  };

  const canCommit =
    proposal !== null &&
    (proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval");
  const hasPreviewLayout = Boolean(proposal?.preview_layout ?? proposal?.layout_preview);
  const modelPresets = MODEL_PRESETS[provider] ?? [];
  const latestProgress =
    progressEvents.length > 0 ? progressEvents[progressEvents.length - 1] : null;
  const diff = proposal?.diff ?? null;
  const diffSummary = diff?.patch_summary ?? diff?.summary ?? "";
  const diffBullets = diff?.bullet_lines ?? [];

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto bg-slate-50/70 p-3 text-xs">
      <div className="mb-2 flex items-center justify-between">
        <div className="flex items-center gap-1.5 font-semibold text-slate-900">
          <Sparkles className="h-4 w-4 text-[#FF9900]" />
          <span>AI Architect (Preview → Approve)</span>
        </div>
        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={() => setShowByok((v) => !v)}
            className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] font-medium ${
              showByok
                ? "bg-[#232F3E] text-white"
                : "bg-slate-200 text-slate-700 hover:bg-slate-300"
            }`}
          >
            <KeyRound className="h-3 w-3" /> BYOK
          </button>
          {onClose ? (
            <button
              type="button"
              onClick={onClose}
              aria-label="Close AI Architect panel"
              title="Close AI panel"
              className="rounded p-0.5 text-slate-400 hover:bg-slate-200/70 hover:text-slate-700"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          ) : null}
        </div>
      </div>

      {/* BYOK Panel (RAM-only) */}
      {showByok ? (
        <div className="mb-2.5 rounded-lg border border-slate-200 bg-white p-2.5 shadow-xs">
          <div className="mb-1.5 flex items-center justify-between">
            <span className="font-semibold text-slate-800">Session BYOK (RAM-Only)</span>
            <span className="inline-flex items-center gap-1 text-[10px] text-emerald-700">
              <ShieldCheck className="h-3 w-3" /> Never stored in browser
            </span>
          </div>
          <div className="mb-2 flex flex-wrap gap-1 text-[10px]">
            {STATUS_PROVIDERS.map((p) => {
              const ready = Boolean(byokStatus[p]);
              return (
                <span
                  key={p}
                  className={`rounded-full px-1.5 py-0.5 font-medium ${
                    ready ? "bg-emerald-100 text-emerald-800" : "bg-slate-100 text-slate-500"
                  }`}
                >
                  {p}: {ready ? "ready" : "not set"}
                </span>
              );
            })}
          </div>
          <div className="flex gap-1.5">
            <select
              aria-label="BYOK Provider"
              value={byokProvider}
              onChange={(e) => {
                setByokProvider(e.target.value as ByokProvider);
                setByokTestResult(null);
                setByokMessage(null);
              }}
              className="rounded border border-slate-300 bg-white px-1.5 py-1 text-[11px]"
            >
              <option value="openai">OpenAI</option>
              <option value="gemini">Gemini</option>
              <option value="bedrock">Bedrock</option>
              <option value="openai_compatible">OpenAI-Compatible</option>
            </select>
            <input
              type="password"
              autoComplete="off"
              value={byokInput}
              onChange={(e) => setByokInput(e.target.value)}
              placeholder="Paste API key (RAM only)"
              className="min-w-0 flex-1 rounded border border-slate-300 px-2 py-1 text-[11px]"
            />
          </div>

          {byokProvider === "openai_compatible" ? (
            <div className="mt-1.5 space-y-1">
              <input
                type="url"
                aria-label="OpenAI-Compatible Base URL"
                value={byokBaseUrl}
                onChange={(e) => setByokBaseUrl(e.target.value)}
                placeholder="https://openrouter.ai/api/v1/chat/completions"
                className="w-full rounded border border-slate-300 px-2 py-1 font-mono text-[10px]"
              />
              <div className="flex flex-wrap items-center gap-1">
                <span className="text-[10px] text-slate-400">Presets:</span>
                {COMPAT_ENDPOINTS.map((ep) => (
                  <button
                    key={ep.label}
                    type="button"
                    onClick={() => setByokBaseUrl(ep.url)}
                    className={`rounded border px-1.5 py-0.5 text-[10px] font-medium ${
                      byokBaseUrl === ep.url
                        ? "border-[#FF9900] bg-amber-50 text-amber-900"
                        : "border-slate-200 bg-slate-50 text-slate-600 hover:bg-slate-100"
                    }`}
                  >
                    {ep.label}
                  </button>
                ))}
              </div>
            </div>
          ) : null}

          <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              disabled={!byokInput.trim()}
              onClick={() => void handleByokSave(false)}
              className="rounded bg-[#232F3E] px-2 py-1 text-[11px] font-semibold text-white hover:bg-slate-700 disabled:opacity-40"
            >
              Set RAM Key
            </button>
            <button
              type="button"
              onClick={() => void handleByokSave(true)}
              className="rounded border border-slate-300 bg-white px-2 py-1 text-[11px] text-slate-700 hover:bg-slate-100"
            >
              Clear Key
            </button>
            {onTestByok ? (
              <button
                type="button"
                disabled={testingByok}
                onClick={() => void handleByokTest()}
                className="inline-flex items-center gap-1 rounded border border-amber-300 bg-amber-50 px-2 py-1 text-[11px] font-medium text-amber-900 hover:bg-amber-100 disabled:opacity-50"
              >
                {testingByok ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <Zap className="h-3 w-3" />
                )}
                Test Key
              </button>
            ) : null}
          </div>

          {byokMessage ? (
            <p
              className={`mt-1 text-[10px] ${
                byokMessage.kind === "ok" ? "text-emerald-700" : "text-red-700"
              }`}
            >
              {byokMessage.text}
            </p>
          ) : null}

          {byokTestResult ? (
            <div
              data-testid="byok-test-result"
              className={`mt-1.5 flex items-center justify-between gap-1.5 rounded px-2 py-1 text-[10px] font-medium ${
                byokTestResult.ok
                  ? "bg-emerald-50 text-emerald-800"
                  : "bg-red-50 text-red-800"
              }`}
            >
              <span className="inline-flex min-w-0 items-center gap-1 truncate">
                {byokTestResult.ok ? (
                  <CheckCircle2 className="h-3 w-3 shrink-0" />
                ) : (
                  <XCircle className="h-3 w-3 shrink-0" />
                )}
                <span className="truncate">
                  {byokTestResult.status}: {byokTestResult.message}
                </span>
              </span>
              <span className="shrink-0 font-mono">{byokTestResult.latency_ms}ms</span>
            </div>
          ) : null}
        </div>
      ) : null}

      {/* Mode toggle */}
      <div className="mb-2 grid grid-cols-2 gap-1 rounded-md bg-slate-200/80 p-0.5">
        <button
          type="button"
          disabled={!hasActiveDoc}
          onClick={() => onModeChange("patch")}
          className={`rounded py-1 text-[11px] font-semibold transition disabled:opacity-40 ${
            mode === "patch" ? "bg-white text-slate-900 shadow-xs" : "text-slate-600"
          }`}
        >
          Patch Active Doc
        </button>
        <button
          type="button"
          onClick={() => onModeChange("generate")}
          className={`rounded py-1 text-[11px] font-semibold transition ${
            mode === "generate" ? "bg-white text-slate-900 shadow-xs" : "text-slate-600"
          }`}
        >
          Generate New
        </button>
      </div>

      {/* Active Selection Pill */}
      {mode === "patch" && selected ? (
        <div
          data-testid="ai-selection-pill"
          className="mb-2 inline-flex items-center gap-1.5 self-start rounded-full border border-amber-300 bg-amber-50 px-2 py-0.5 text-[10px] font-medium text-amber-900"
        >
          <Target className="h-3 w-3 text-[#FF9900]" />
          <span>
            Targeting: {selected.type} {selected.id}
          </span>
        </div>
      ) : null}

      <form onSubmit={handleSubmit} className="space-y-2">
        {/* Provider + Model */}
        <div className="grid grid-cols-2 gap-1.5">
          <select
            aria-label="AI Provider"
            value={provider}
            onChange={(e) => {
              setProvider(e.target.value);
              setModel("");
            }}
            className="rounded border border-slate-300 bg-white px-2 py-1 text-xs"
          >
            <option value="mock">mock (Offline)</option>
            <option value="ollama">ollama (Local)</option>
            <option value="openai">openai {byokStatus.openai ? "✓" : "(key needed)"}</option>
            <option value="gemini">gemini {byokStatus.gemini ? "✓" : "(key needed)"}</option>
            <option value="bedrock">
              bedrock {byokStatus.bedrock ? "✓" : "(key needed)"}
            </option>
            <option value="openai_compatible">
              openai_compatible {byokStatus.openai_compatible ? "✓" : "(key needed)"}
            </option>
          </select>
          <input
            type="text"
            aria-label="AI Model"
            list="p2a-ai-model-presets"
            value={model}
            onChange={(e) => setModel(e.target.value)}
            placeholder="Model (optional)"
            className="rounded border border-slate-300 bg-white px-2 py-1 text-xs"
          />
          <datalist id="p2a-ai-model-presets">
            {modelPresets.map((m) => (
              <option key={m} value={m} />
            ))}
          </datalist>
        </div>

        {/* Model Preset Chips */}
        {modelPresets.length > 0 ? (
          <div className="flex flex-wrap gap-1">
            {modelPresets.map((preset) => (
              <button
                key={preset}
                type="button"
                onClick={() => setModel(preset)}
                className={`rounded-full border px-1.5 py-0.5 font-mono text-[10px] transition ${
                  model === preset
                    ? "border-[#232F3E] bg-[#232F3E] text-white"
                    : "border-slate-200 bg-white text-slate-600 hover:border-slate-400"
                }`}
              >
                {preset}
              </button>
            ))}
          </div>
        ) : null}

        {mode === "generate" ? (
          <input
            type="text"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            placeholder="Architecture Title"
            className="w-full rounded border border-slate-300 bg-white px-2 py-1 text-xs"
          />
        ) : null}

        {/* 1-Click Prompt Templates */}
        <div className="flex flex-wrap gap-1">
          {mode === "generate"
            ? GENERATE_TEMPLATES.map((tpl) => (
                <button
                  key={tpl.label}
                  type="button"
                  onClick={() => {
                    setTitle(tpl.title);
                    setPrompt(tpl.prompt);
                  }}
                  className="rounded-full border border-slate-200 bg-white px-2 py-0.5 text-[10px] font-medium text-slate-700 hover:border-[#FF9900] hover:bg-amber-50"
                >
                  {tpl.label}
                </button>
              ))
            : PATCH_TEMPLATES.map((tpl) => (
                <button
                  key={tpl.label}
                  type="button"
                  onClick={() => setPrompt(tpl.prompt)}
                  className="rounded-full border border-slate-200 bg-white px-2 py-0.5 text-[10px] font-medium text-slate-700 hover:border-[#FF9900] hover:bg-amber-50"
                >
                  {tpl.label}
                </button>
              ))}
        </div>

        <textarea
          rows={3}
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          placeholder="Describe AWS architecture changes (Rust computes all layout coordinates)..."
          className="w-full resize-none rounded-md border border-slate-300 bg-white p-2 text-xs text-slate-800 focus:border-[#FF9900] focus:outline-none"
        />

        {/* Vision / Image-to-Architecture Upload */}
        <div
          data-testid="ai-image-dropzone"
          onDragOver={(e) => {
            e.preventDefault();
            setIsDraggingImage(true);
          }}
          onDragLeave={() => setIsDraggingImage(false)}
          onDrop={(e) => {
            e.preventDefault();
            setIsDraggingImage(false);
            handleImageFile(e.dataTransfer.files?.[0]);
          }}
          className={`rounded-md border border-dashed p-1.5 transition ${
            isDraggingImage
              ? "border-[#FF9900] bg-amber-50/70"
              : "border-slate-300 bg-white/80"
          }`}
        >
          <input
            ref={imageInputRef}
            type="file"
            accept=".png,.jpg,.jpeg,.webp"
            data-testid="ai-image-input"
            aria-label="Upload Diagram Image"
            className="hidden"
            onChange={(e) => {
              handleImageFile(e.target.files?.[0]);
              e.target.value = "";
            }}
          />
          {attachedImage ? (
            <div className="flex items-center gap-2">
              <img
                src={attachedImage.previewUrl}
                alt="Attached architecture diagram preview"
                className="h-9 w-9 shrink-0 rounded border border-slate-200 object-cover"
              />
              <div className="min-w-0 flex-1">
                <div className="truncate text-[11px] font-medium text-slate-800">
                  {attachedImage.fileName}
                </div>
                <div className="text-[10px] text-slate-500">
                  {Math.max(1, Math.round(attachedImage.sizeBytes / 1024))} KiB ·{" "}
                  {attachedImage.attachment.mime_type}
                </div>
              </div>
              <button
                type="button"
                aria-label="Clear attached image"
                onClick={() => {
                  setAttachedImage(null);
                  setImageError(null);
                }}
                className="rounded border border-slate-200 bg-white px-1.5 py-0.5 text-[10px] text-slate-600 hover:bg-slate-100"
              >
                Clear
              </button>
            </div>
          ) : (
            <div className="flex items-center justify-between gap-2">
              <button
                type="button"
                onClick={() => imageInputRef.current?.click()}
                className="inline-flex items-center gap-1 rounded border border-slate-200 bg-slate-50 px-2 py-0.5 text-[10px] font-medium text-slate-700 hover:bg-slate-100"
              >
                <ImagePlus className="h-3 w-3 text-[#FF9900]" />
                Upload Diagram Image
              </button>
              <span className="text-[10px] text-slate-400">PNG/JPG/WebP ≤ 4 MiB</span>
            </div>
          )}
          {attachedImage && (provider === "ollama" || provider === "bedrock") ? (
            <p className="mt-1 text-[10px] text-amber-700">
              Vision works best on openai, gemini, openai_compatible, or mock.
            </p>
          ) : null}
          {imageError ? <p className="mt-1 text-[10px] text-red-700">{imageError}</p> : null}
        </div>

        <button
          type="submit"
          disabled={busy || (!prompt.trim() && !attachedImage)}
          className="flex w-full items-center justify-center gap-1.5 rounded-md bg-[#232F3E] py-1.5 text-xs font-semibold text-white hover:bg-slate-800 disabled:opacity-40"
        >
          {busy ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin text-[#FF9900]" />
          ) : (
            <Sparkles className="h-3.5 w-3.5 text-[#FF9900]" />
          )}
          {mode === "generate" ? "Generate Preview" : "Propose Semantic Patch"}
        </button>
      </form>

      {/* Live SSE Progress Feed */}
      {busy || progressEvents.length > 0 ? (
        <div
          data-testid="ai-progress-feed"
          className="mt-2 rounded-md border border-slate-200 bg-slate-900 px-2.5 py-1.5 text-[10px] text-slate-100"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="inline-flex min-w-0 items-center gap-1.5 font-medium">
              {busy ? (
                <Loader2 className="h-3 w-3 shrink-0 animate-spin text-[#FF9900]" />
              ) : latestProgress?.stage === "failed" ? (
                <XCircle className="h-3 w-3 shrink-0 text-rose-400" />
              ) : (
                <CheckCircle2 className="h-3 w-3 shrink-0 text-emerald-400" />
              )}
              <span className="truncate">
                {latestProgress
                  ? formatProgressText(latestProgress)
                  : `Running ${provider} AI pipeline...`}
              </span>
            </span>
            {latestProgress && latestProgress.max_rounds > 0 ? (
              <span className="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[9px] text-amber-300">
                R{latestProgress.round}/{latestProgress.max_rounds}
              </span>
            ) : null}
          </div>
          {progressEvents.length > 1 ? (
            <div className="mt-1 space-y-0.5 border-t border-slate-800 pt-1 text-[9px] text-slate-400">
              {progressEvents.slice(-3, -1).map((ev, idx) => (
                <div key={`${ev.stage}-${ev.round}-${idx}`} className="truncate">
                  · {formatProgressText(ev)}
                </div>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}

      {/* Proposal Diff Review Card */}
      {proposal ? (
        <div
          data-testid="ai-proposal-card"
          className="mt-2.5 flex min-h-0 flex-col rounded-lg border border-slate-200 bg-white p-2.5 shadow-xs"
        >
          <div className="flex items-center justify-between gap-2 border-b border-slate-100 pb-1.5">
            <span
              className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[10px] font-bold ${
                canCommit ? "bg-emerald-100 text-emerald-800" : "bg-red-100 text-red-800"
              }`}
            >
              {canCommit ? (
                <CheckCircle2 className="h-3 w-3" />
              ) : (
                <XCircle className="h-3 w-3" />
              )}
              {proposal.status}
            </span>
            <span className="font-mono text-[10px] text-slate-500">
              {proposal.provenance.provider_id} · {proposal.rounds_used} round(s)
            </span>
          </div>

          {hasPreviewLayout && onToggleVisualPreview ? (
            <button
              type="button"
              data-testid="toggle-visual-preview"
              onClick={() => onToggleVisualPreview(!visualPreviewActive)}
              className={`mt-2 flex w-full items-center justify-center gap-1.5 rounded border px-2 py-1 text-[11px] font-semibold transition ${
                visualPreviewActive
                  ? "border-emerald-300 bg-emerald-50 text-emerald-800 hover:bg-emerald-100"
                  : "border-slate-300 bg-slate-50 text-slate-700 hover:bg-slate-100"
              }`}
            >
              {visualPreviewActive ? (
                <Eye className="h-3.5 w-3.5" />
              ) : (
                <EyeOff className="h-3.5 w-3.5" />
              )}
              Preview on Canvas: {visualPreviewActive ? "ON" : "OFF"}
            </button>
          ) : null}

          {diff ? (
            <div className="mt-2 space-y-1.5">
              {diffSummary ? (
                <div className="font-semibold text-slate-800">{diffSummary}</div>
              ) : null}
              {(diff.added_nodes?.length ||
                diff.updated_nodes?.length ||
                diff.deleted_nodes?.length ||
                diff.added_containers?.length ||
                diff.added_edges?.length) ? (
                <div className="flex flex-wrap gap-1 font-mono text-[10px]">
                  {diff.added_nodes?.length ? (
                    <span className="rounded bg-emerald-50 px-1.5 py-0.5 text-emerald-700">
                      +{diff.added_nodes.length} nodes
                    </span>
                  ) : null}
                  {diff.updated_nodes?.length ? (
                    <span className="rounded bg-amber-50 px-1.5 py-0.5 text-amber-800">
                      ~{diff.updated_nodes.length} nodes
                    </span>
                  ) : null}
                  {diff.deleted_nodes?.length ? (
                    <span className="rounded bg-rose-50 px-1.5 py-0.5 text-rose-700">
                      -{diff.deleted_nodes.length} nodes
                    </span>
                  ) : null}
                  {diff.added_containers?.length ? (
                    <span className="rounded bg-emerald-50 px-1.5 py-0.5 text-emerald-700">
                      +{diff.added_containers.length} containers
                    </span>
                  ) : null}
                  {diff.added_edges?.length ? (
                    <span className="rounded bg-sky-50 px-1.5 py-0.5 text-sky-700">
                      +{diff.added_edges.length} edges
                    </span>
                  ) : null}
                </div>
              ) : null}
              {diff.has_destructive_deletes ? (
                <div className="flex items-center gap-1 rounded bg-red-50 px-2 py-1 text-[11px] font-medium text-red-700">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                  Contains destructive deletes — review carefully.
                </div>
              ) : null}
              {diffBullets.length > 0 ? (
                <ul className="max-h-36 space-y-0.5 overflow-y-auto rounded bg-slate-950 p-2 font-mono text-[10px]">
                  {diffBullets.map((line, i) => {
                    const trimmed = line.trim();
                    const color =
                      trimmed.startsWith("+") || trimmed.toLowerCase().includes("add")
                        ? "text-emerald-400"
                        : trimmed.startsWith("-") || trimmed.toLowerCase().includes("delete")
                          ? "text-rose-400"
                          : "text-amber-300";
                    return (
                      <li key={i} className={color}>
                        {line}
                      </li>
                    );
                  })}
                </ul>
              ) : null}
            </div>
          ) : null}

          {proposal.traces && proposal.traces.length > 0 ? (
            <div className="mt-2 flex flex-wrap gap-1 text-[10px]">
              {proposal.traces.map((tr, i) => (
                <span
                  key={`${tr.round}-${i}`}
                  className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-slate-600"
                >
                  R{tr.round}: {tr.error_count ?? 0} err
                  {tr.status ? ` (${tr.status})` : ""}
                </span>
              ))}
            </div>
          ) : null}

          {proposal.validation && proposal.validation.issues.length > 0 ? (
            <div className="mt-2 space-y-1">
              <div className="text-[10px] font-semibold uppercase text-slate-500">
                Validation ({proposal.validation.issues.length})
              </div>
              {proposal.validation.issues.slice(0, 6).map((iss, i) => (
                <div
                  key={i}
                  className={`rounded px-1.5 py-1 text-[10px] ${
                    iss.severity === "error"
                      ? "bg-red-50 text-red-800"
                      : "bg-amber-50 text-amber-800"
                  }`}
                >
                  <span className="font-mono font-bold">{iss.code}</span>: {iss.message}
                </div>
              ))}
            </div>
          ) : null}

          <div className="mt-2.5 flex gap-1.5 pt-1">
            <button
              type="button"
              disabled={!canCommit || busy}
              onClick={onApproveCommit}
              className="flex-1 rounded-md bg-emerald-600 py-1.5 text-xs font-semibold text-white hover:bg-emerald-700 disabled:opacity-40"
            >
              Approve &amp; Commit
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={onDiscardProposal}
              className="rounded-md border border-slate-300 bg-white px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
            >
              Discard
            </button>
          </div>
        </div>
      ) : (
        <p className="mt-2.5 rounded-lg border border-dashed border-slate-300 p-2.5 text-center text-[11px] text-slate-500">
          AI never auto-commits or computes coordinates. Every proposal is validated by Rust and
          shown as a diff for explicit approval.
        </p>
      )}

      {/* Multi-turn Session Chat History (RAM-only) */}
      {chatHistory.length > 0 ? (
        <div
          data-testid="ai-chat-history"
          className="mt-2.5 rounded-lg border border-slate-200 bg-white p-2"
        >
          <div className="mb-1 flex items-center justify-between text-[10px] font-semibold text-slate-500">
            <span>Session History ({chatHistory.length})</span>
            <button
              type="button"
              onClick={() => setChatHistory([])}
              className="text-slate-400 hover:text-slate-700"
            >
              Clear
            </button>
          </div>
          <div className="max-h-28 space-y-1 overflow-y-auto text-[10px]">
            {chatHistory.map((item) => (
              <div
                key={item.id}
                className={`rounded px-2 py-1 ${
                  item.role === "user"
                    ? "bg-slate-100 text-slate-800"
                    : item.ok === false
                      ? "bg-red-50 text-red-800"
                      : "bg-emerald-50 text-emerald-900"
                }`}
              >
                <span className="mr-1 font-semibold uppercase">
                  {item.role === "user" ? item.mode ?? "you" : item.provider ?? "ai"}:
                </span>
                <span>{item.text}</span>
                {item.imageName ? (
                  <span className="ml-1 rounded bg-white/80 px-1 font-mono text-[9px] text-slate-600">
                    [img: {item.imageName}]
                  </span>
                ) : null}
              </div>
            ))}
          </div>
        </div>
      ) : null}
    </div>
  );
};

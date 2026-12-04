import React, { Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowUpRight,
  CheckCircle2,
  Cpu,
  Eye,
  EyeOff,
  ImagePlus,
  Loader2,
  Plus,
  Sparkles,
  Target,
  X,
  XCircle
} from "lucide-react";

import type {
  AiImageAttachment,
  AiProgressEvent,
  AiProposalDto,
  ByokTestResult,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput,
  ThemePreset
} from "../api/types";

const AiModelsSidebar = lazy(() => import("./AiModelsSidebar"));

export type AiMode = "patch" | "generate";

export interface AiAssistantDrawerProps {
  theme?: ThemePreset;
  hasActiveDoc: boolean;
  mode: AiMode;
  sessionModels: SessionModelProfile[];
  selectedModelKey: string;
  hiddenBuiltins?: string[];
  proposal: AiProposalDto | null;
  visualPreviewActive?: boolean;
  selected?: { type: "node" | "container"; id: string } | null;
  progressEvents?: AiProgressEvent[];
  busy: boolean;
  onModeChange: (mode: AiMode) => void;
  onSelectModelKey: (key: string) => void;
  onHiddenBuiltinsChange?: (next: string[]) => void;
  onSaveModel: (input: SaveSessionModelInput) => Promise<SessionModelProfile>;
  onDeleteModel: (id: string) => Promise<void>;
  onTestModel: (input: TestSessionModelInput) => Promise<ByokTestResult>;
  onToggleVisualPreview?: (show: boolean) => void;
  onRunProposal: (opts: {
    mode: AiMode;
    prompt: string;
    provider: string;
    model?: string;
    modelProfileId?: string;
    title?: string;
    requestId?: string;
    image?: AiImageAttachment | null;
  }) => void;
  onApproveCommit: () => void;
  onDiscardProposal: () => void;
  onClose?: () => void;
}

interface AttachedImageState {
  attachment: AiImageAttachment;
  previewUrl: string;
  fileName: string;
  sizeBytes: number;
  width?: number;
  height?: number;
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

const GENERATE_TEMPLATES = [
  {
    label: "3-Tier HA Web",
    subtitle: "CloudFront · ALB · ECS · Multi-AZ RDS",
    title: "3-Tier HA Web App",
    prompt:
      "Design a 3-tier high-availability web architecture inside AWS Cloud and a Production VPC with Public Subnet (ALB), Private App Subnet (ECS Fargate), Private Data Subnet (Multi-AZ RDS PostgreSQL + ElastiCache Redis), plus CloudFront, WAF, and S3 static assets."
  },
  {
    label: "Serverless API",
    subtitle: "API GW · Lambda · DynamoDB · Cognito",
    title: "Serverless AWS API",
    prompt:
      "Design a serverless API inside AWS Cloud with CloudFront, API Gateway, AWS Lambda handlers, DynamoDB table, Cognito auth, and S3 bucket."
  },
  {
    label: "Event-Driven EDA",
    subtitle: "EventBridge · SQS · SNS · Workers",
    title: "Event-Driven Microservices",
    prompt:
      "Design an event-driven architecture inside AWS Cloud with API Gateway, EventBridge bus, SQS queue, SNS topic, Lambda workers, DynamoDB, and S3 event archive."
  },
  {
    label: "Data Lake",
    subtitle: "Kinesis · S3 · Glue · Athena",
    title: "AWS Serverless Data Lake",
    prompt:
      "Design an AWS serverless data lake inside AWS Cloud with Kinesis Data Streams, S3 raw and curated buckets, AWS Glue ETL, Amazon Athena, and QuickSight."
  }
] as const;

const PATCH_TEMPLATES = [
  {
    label: "Add CloudFront + WAF",
    subtitle: "Edge CDN & firewall in front of ingress",
    prompt: "Add Amazon CloudFront CDN and AWS WAF in front of the public ingress tier."
  },
  {
    label: "Add Multi-AZ RDS",
    subtitle: "PostgreSQL database in private data tier",
    prompt:
      "Add a Multi-AZ Amazon RDS PostgreSQL database in a private data subnet and connect the compute tier to it."
  },
  {
    label: "Add SQS + Worker",
    subtitle: "Async queue & Lambda background consumer",
    prompt:
      "Add an Amazon SQS queue and an async AWS Lambda worker to decouple background processing."
  },
  {
    label: "Add Redis Cache",
    subtitle: "Low-latency ElastiCache for app tier",
    prompt:
      "Add an Amazon ElastiCache Redis cluster in the private subnet and connect the application tier."
  }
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

function pickNextVisibleModelKey(
  models: SessionModelProfile[],
  hidden: readonly string[]
): string {
  if (models.length > 0) return `profile:${models[0].id}`;
  if (!hidden.includes("builtin:mock")) return "builtin:mock";
  if (!hidden.includes("builtin:ollama")) return "builtin:ollama";
  return "";
}

export const AiAssistantDrawer: React.FC<AiAssistantDrawerProps> = ({
  theme = "system",
  hasActiveDoc,
  mode,
  sessionModels,
  selectedModelKey,
  hiddenBuiltins = [],
  proposal,
  visualPreviewActive = false,
  selected = null,
  progressEvents = [],
  busy,
  onModeChange,
  onSelectModelKey,
  onHiddenBuiltinsChange,
  onSaveModel,
  onDeleteModel,
  onTestModel,
  onToggleVisualPreview,
  onRunProposal,
  onApproveCommit,
  onDiscardProposal,
  onClose
}) => {
  const isLight = theme === "light";
  const [activeView, setActiveView] = useState<"architect" | "models">("architect");
  const [title, setTitle] = useState("Production AWS Architecture");
  const [prompt, setPrompt] = useState(
    "Add CloudFront CDN in front of ALB and enable Multi-AZ RDS"
  );

  const [attachedImage, setAttachedImage] = useState<AttachedImageState | null>(null);
  const [imageError, setImageError] = useState<string | null>(null);
  const [isDraggingImage, setIsDraggingImage] = useState(false);
  const imageInputRef = useRef<HTMLInputElement | null>(null);
  const promptInputRef = useRef<HTMLTextAreaElement | null>(null);
  const scrollEndRef = useRef<HTMLDivElement | null>(null);

  const [chatHistory, setChatHistory] = useState<ChatEntry[]>([]);
  const lastProposalIdRef = useRef<string | null>(null);

  const showBuiltinMock = !hiddenBuiltins.includes("builtin:mock");
  const showBuiltinOllama = !hiddenBuiltins.includes("builtin:ollama");

  const resolvedModel = useMemo(() => {
    const buildProfile = (profile: SessionModelProfile) => ({
      key: `profile:${profile.id}`,
      provider: profile.protocol,
      model: profile.model_id,
      modelProfileId: profile.id,
      label: `${profile.model_id} · ${profile.provider_preset}`
    });
    const mockModel = {
      key: "builtin:mock",
      provider: "mock",
      model: undefined,
      modelProfileId: undefined,
      label: "Mock (Offline)"
    };
    const ollamaModel = {
      key: "builtin:ollama",
      provider: "ollama",
      model: "llama3.1:8b",
      modelProfileId: undefined,
      label: "Ollama — llama3.1:8b (Local)"
    };

    if (selectedModelKey.startsWith("profile:")) {
      const profileId = selectedModelKey.slice("profile:".length);
      const profile = sessionModels.find((m) => m.id === profileId);
      if (profile) return buildProfile(profile);
    }
    if (selectedModelKey === "builtin:ollama" && showBuiltinOllama) {
      return ollamaModel;
    }
    if (selectedModelKey === "builtin:mock" && showBuiltinMock) {
      return mockModel;
    }

    if (sessionModels.length > 0) return buildProfile(sessionModels[0]);
    if (showBuiltinMock) return mockModel;
    if (showBuiltinOllama) return ollamaModel;
    return null;
  }, [selectedModelKey, sessionModels, showBuiltinMock, showBuiltinOllama]);

  useEffect(() => {
    const nextKey = resolvedModel?.key ?? "";
    if (nextKey !== selectedModelKey) {
      onSelectModelKey(nextKey);
    }
  }, [resolvedModel?.key, selectedModelKey, onSelectModelKey]);

  const handleHideBuiltin = (key: string) => {
    const nextHidden = hiddenBuiltins.includes(key)
      ? hiddenBuiltins
      : [...hiddenBuiltins, key];
    onHiddenBuiltinsChange?.(nextHidden);
    if (selectedModelKey === key || !resolvedModel) {
      onSelectModelKey(pickNextVisibleModelKey(sessionModels, nextHidden));
    }
  };

  const handleRestoreBuiltins = () => {
    onHiddenBuiltinsChange?.([]);
    if (!resolvedModel || !selectedModelKey) {
      onSelectModelKey(pickNextVisibleModelKey(sessionModels, []));
    }
  };

  const handleDeleteModel = async (id: string) => {
    await onDeleteModel(id);
    if (selectedModelKey === `profile:${id}`) {
      const remaining = sessionModels.filter((m) => m.id !== id);
      onSelectModelKey(pickNextVisibleModelKey(remaining, hiddenBuiltins));
    }
  };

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

  useEffect(() => {
    if (chatHistory.length > 0 || proposal || progressEvents.length > 0) {
      scrollEndRef.current?.scrollIntoView?.({ behavior: "smooth", block: "end" });
    }
  }, [chatHistory.length, proposal?.proposal_id, progressEvents.length]);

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
      if (typeof Image !== "undefined") {
        const img = new Image();
        img.onload = () => {
          if (img.naturalWidth > 0 && img.naturalHeight > 0) {
            setAttachedImage((prev) =>
              prev && prev.previewUrl === result
                ? { ...prev, width: img.naturalWidth, height: img.naturalHeight }
                : prev
            );
          }
        };
        img.src = result;
      }
    };
    reader.onerror = () => setImageError("Failed to read image file.");
    reader.readAsDataURL(file);
  };

  const submitProposal = () => {
    if (busy || !resolvedModel) return;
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
        provider: resolvedModel.provider,
        text: effectivePrompt,
        imageName: attachedImage?.fileName
      }
    ]);
    onRunProposal({
      mode,
      prompt: effectivePrompt,
      provider: resolvedModel.provider,
      model: resolvedModel.model,
      modelProfileId: resolvedModel.modelProfileId,
      title: mode === "generate" ? title.trim() || undefined : undefined,
      requestId,
      image: attachedImage?.attachment ?? null
    });
  };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    submitProposal();
  };

  const canCommit =
    proposal !== null &&
    (proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval");
  const hasPreviewLayout = Boolean(proposal?.preview_layout ?? proposal?.layout_preview);
  const latestProgress =
    progressEvents.length > 0 ? progressEvents[progressEvents.length - 1] : null;
  const diff = proposal?.diff ?? null;
  const diffSummary = diff?.patch_summary ?? diff?.summary ?? "";
  const diffBullets = diff?.bullet_lines ?? [];
  const isIdle =
    chatHistory.length === 0 && !proposal && !busy && progressEvents.length === 0;

  const optionClass = isLight
    ? "bg-white text-slate-900"
    : "bg-[#0d182d] text-slate-100";

  return (
    <div
      data-testid="ai-assistant-drawer"
      className={`flex min-h-0 flex-1 flex-col overflow-hidden text-xs ${
        isLight ? "bg-slate-50/75 text-slate-900" : "bg-[#0d182d] text-slate-100"
      }`}
    >
      {activeView === "models" ? (
        <Suspense
          fallback={
            <div
              className={`flex flex-1 items-center justify-center text-xs ${
                isLight ? "bg-slate-50/70 text-slate-500" : "bg-[#0d182d] text-slate-400"
              }`}
            >
              Loading AI Models...
            </div>
          }
        >
          <AiModelsSidebar
            theme={theme}
            sessionModels={sessionModels}
            selectedModelKey={resolvedModel?.key ?? ""}
            hiddenBuiltins={hiddenBuiltins}
            busy={busy}
            onSelectModelKey={onSelectModelKey}
            onHideBuiltin={handleHideBuiltin}
            onRestoreBuiltins={handleRestoreBuiltins}
            onSaveModel={onSaveModel}
            onDeleteModel={handleDeleteModel}
            onTestModel={onTestModel}
            onBack={() => setActiveView("architect")}
            onClose={onClose}
          />
        </Suspense>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
          {/* Zone 1 — Sticky Header */}
          <div
            className={`shrink-0 border-b px-3.5 pt-3 pb-2.5 ${
              isLight
                ? "border-slate-200/90 bg-white/95"
                : "border-slate-700/75 bg-[#0a1426]/95"
            }`}
          >
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-center gap-2">
                <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-gradient-to-br from-[#FF9900] to-amber-500 text-slate-950 shadow-sm">
                  <Sparkles className="h-3.5 w-3.5" />
                </span>
                <div className="flex min-w-0 items-center gap-1.5">
                  <span
                    className={`truncate text-[13px] font-semibold tracking-tight ${
                      isLight ? "text-slate-900" : "text-white"
                    }`}
                  >
                    AI Architect
                  </span>
                  <span
                    className={`shrink-0 rounded-full px-1.5 py-0.5 text-[9px] font-semibold ${
                      isLight
                        ? "bg-amber-100/80 text-amber-800 ring-1 ring-amber-200/80"
                        : "bg-amber-500/15 text-amber-300 ring-1 ring-amber-400/30"
                    }`}
                  >
                    Preview → Approve
                  </span>
                </div>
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

            {/* Segmented Mode Switcher */}
            <div
              className={`mt-2.5 grid grid-cols-2 gap-1 rounded-xl border p-0.5 ${
                isLight
                  ? "border-slate-200/90 bg-slate-100/90"
                  : "border-slate-700/75 bg-[#070f1e]"
              }`}
            >
              <button
                type="button"
                disabled={!hasActiveDoc}
                onClick={() => onModeChange("patch")}
                className={`rounded-lg py-1.5 text-[11px] font-semibold transition disabled:cursor-not-allowed disabled:opacity-40 ${
                  mode === "patch"
                    ? isLight
                      ? "bg-white text-slate-900 shadow-xs ring-1 ring-slate-200/80"
                      : "bg-[#172847] text-white shadow-xs ring-1 ring-slate-600/70"
                    : isLight
                      ? "text-slate-600 hover:text-slate-900"
                      : "text-slate-400 hover:text-slate-200"
                }`}
              >
                Patch Active Doc
              </button>
              <button
                type="button"
                onClick={() => onModeChange("generate")}
                className={`rounded-lg py-1.5 text-[11px] font-semibold transition ${
                  mode === "generate"
                    ? isLight
                      ? "bg-white text-slate-900 shadow-xs ring-1 ring-slate-200/80"
                      : "bg-[#172847] text-white shadow-xs ring-1 ring-slate-600/70"
                    : isLight
                      ? "text-slate-600 hover:text-slate-900"
                      : "text-slate-400 hover:text-slate-200"
                }`}
              >
                Generate New
              </button>
            </div>

            {/* Active Selection Pill */}
            {mode === "patch" && selected ? (
              <div
                data-testid="ai-selection-pill"
                className={`mt-2 inline-flex max-w-full items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[10px] font-medium ${
                  isLight
                    ? "border-amber-300 bg-amber-50 text-amber-900"
                    : "border-amber-400/35 bg-amber-500/15 text-amber-200"
                }`}
              >
                <Target className="h-3 w-3 shrink-0 text-[#FF9900]" />
                <span className="truncate">
                  Targeting: {selected.type} {selected.id}
                </span>
              </div>
            ) : null}
          </div>

          {/* Zone 2 — Scrollable Middle Workspace */}
          <div className="min-h-0 flex-1 overflow-y-auto px-3.5 py-3">
            {isIdle ? (
              <div className="flex h-full flex-col justify-between gap-4">
                <div>
                  <div className="flex flex-col items-center pt-3 pb-4 text-center">
                    <div
                      className={`flex h-11 w-11 items-center justify-center rounded-2xl ${
                        isLight
                          ? "bg-gradient-to-br from-amber-100 to-orange-50 text-[#FF9900] ring-1 ring-amber-300/80 shadow-xs"
                          : "bg-gradient-to-br from-[#FF9900]/20 to-amber-500/5 text-[#FF9900] ring-1 ring-amber-400/35 shadow-[0_0_24px_rgba(255,153,0,0.16)]"
                      }`}
                    >
                      <Sparkles className="h-5 w-5" />
                    </div>
                    <h2
                      className={`mt-3 text-[13px] font-semibold tracking-tight ${
                        isLight ? "text-slate-900" : "text-white"
                      }`}
                    >
                      {mode === "generate"
                        ? "Generate a new AWS architecture"
                        : "Refine your AWS diagram"}
                    </h2>
                    <p
                      className={`mt-1 max-w-[268px] text-[11px] leading-relaxed ${
                        isLight ? "text-slate-500" : "text-slate-400"
                      }`}
                    >
                      {mode === "generate"
                        ? "Describe your workload or drop a screenshot — Rust validates every scope and computes clean layout."
                        : "Describe semantic changes or drop a reference diagram — Rust preserves pinned positions and previews diffs."}
                    </p>
                  </div>

                  {/* Starter Prompt Cards */}
                  <div className="mb-2 flex items-center justify-between">
                    <span
                      className={`text-[10px] font-semibold tracking-wider uppercase ${
                        isLight ? "text-slate-500" : "text-slate-400"
                      }`}
                    >
                      Starter Prompts
                    </span>
                    <span
                      className={`text-[10px] ${
                        isLight ? "text-slate-400" : "text-slate-500"
                      }`}
                    >
                      Click to fill
                    </span>
                  </div>

                  <div className="grid grid-cols-2 gap-2">
                    {mode === "generate"
                      ? GENERATE_TEMPLATES.map((tpl) => (
                          <button
                            key={tpl.label}
                            type="button"
                            onClick={() => {
                              setTitle(tpl.title);
                              setPrompt(tpl.prompt);
                              promptInputRef.current?.focus();
                            }}
                            className={`group flex flex-col justify-between rounded-xl border p-2.5 text-left transition ${
                              isLight
                                ? "border-slate-200/90 bg-white shadow-2xs hover:border-[#FF9900] hover:bg-amber-50/40"
                                : "border-slate-700/75 bg-[#111f38]/90 hover:border-[#FF9900]/70 hover:bg-[#162745]"
                            }`}
                          >
                            <div className="flex items-start justify-between gap-1">
                              <span
                                className={`text-[11px] font-semibold leading-snug ${
                                  isLight ? "text-slate-800" : "text-slate-100"
                                }`}
                              >
                                {tpl.label}
                              </span>
                              <ArrowUpRight
                                className={`h-3 w-3 shrink-0 transition ${
                                  isLight
                                    ? "text-slate-300 group-hover:text-[#FF9900]"
                                    : "text-slate-500 group-hover:text-[#FF9900]"
                                }`}
                              />
                            </div>
                            <span
                              className={`mt-1 line-clamp-2 text-[10px] leading-snug ${
                                isLight ? "text-slate-500" : "text-slate-400"
                              }`}
                            >
                              {tpl.subtitle}
                            </span>
                          </button>
                        ))
                      : PATCH_TEMPLATES.map((tpl) => (
                          <button
                            key={tpl.label}
                            type="button"
                            onClick={() => {
                              setPrompt(tpl.prompt);
                              promptInputRef.current?.focus();
                            }}
                            className={`group flex flex-col justify-between rounded-xl border p-2.5 text-left transition ${
                              isLight
                                ? "border-slate-200/90 bg-white shadow-2xs hover:border-[#FF9900] hover:bg-amber-50/40"
                                : "border-slate-700/75 bg-[#111f38]/90 hover:border-[#FF9900]/70 hover:bg-[#162745]"
                            }`}
                          >
                            <div className="flex items-start justify-between gap-1">
                              <span
                                className={`text-[11px] font-semibold leading-snug ${
                                  isLight ? "text-slate-800" : "text-slate-100"
                                }`}
                              >
                                {tpl.label}
                              </span>
                              <ArrowUpRight
                                className={`h-3 w-3 shrink-0 transition ${
                                  isLight
                                    ? "text-slate-300 group-hover:text-[#FF9900]"
                                    : "text-slate-500 group-hover:text-[#FF9900]"
                                }`}
                              />
                            </div>
                            <span
                              className={`mt-1 line-clamp-2 text-[10px] leading-snug ${
                                isLight ? "text-slate-500" : "text-slate-400"
                              }`}
                            >
                              {tpl.subtitle}
                            </span>
                          </button>
                        ))}
                  </div>
                </div>

                <div
                  className={`rounded-xl border border-dashed px-3 py-2 text-center text-[10px] leading-relaxed ${
                    isLight
                      ? "border-slate-300/90 bg-white/70 text-slate-500"
                      : "border-slate-700/75 bg-[#0a1426]/60 text-slate-400"
                  }`}
                >
                  AI never auto-commits or invents coordinates. Every change is validated by Rust
                  and previewed as a diff.
                </div>
              </div>
            ) : (
              <div className="space-y-3">
                {/* Chat History Bubbles */}
                {chatHistory.length > 0 ? (
                  <div data-testid="ai-chat-history" className="space-y-2">
                    <div className="flex items-center justify-between">
                      <span
                        className={`text-[10px] font-semibold tracking-wider uppercase ${
                          isLight ? "text-slate-500" : "text-slate-400"
                        }`}
                      >
                        Conversation ({chatHistory.length})
                      </span>
                      <button
                        type="button"
                        onClick={() => setChatHistory([])}
                        className={`rounded px-1.5 py-0.5 text-[10px] font-medium transition ${
                          isLight
                            ? "text-slate-400 hover:bg-slate-200/70 hover:text-slate-700"
                            : "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
                        }`}
                      >
                        Clear
                      </button>
                    </div>
                    <div className="space-y-2">
                      {chatHistory.map((item) =>
                        item.role === "user" ? (
                          <div key={item.id} className="flex justify-end">
                            <div
                              className={`max-w-[90%] rounded-2xl rounded-br-sm border px-3 py-2 text-[11px] leading-relaxed ${
                                isLight
                                  ? "border-amber-200/90 bg-amber-50/90 text-slate-900"
                                  : "border-amber-500/30 bg-amber-500/15 text-amber-50"
                              }`}
                            >
                              <div className="mb-0.5 flex items-center justify-between gap-2 text-[9px] font-semibold tracking-wide uppercase opacity-75">
                                <span>{item.mode === "generate" ? "Generate" : "Patch"}</span>
                                {item.imageName ? (
                                  <span
                                    className={`truncate rounded px-1 py-0.5 font-mono normal-case ${
                                      isLight
                                        ? "bg-white/90 text-slate-700"
                                        : "bg-[#091121]/70 text-amber-200"
                                    }`}
                                  >
                                    img: {item.imageName}
                                  </span>
                                ) : null}
                              </div>
                              <p className="break-words">{item.text}</p>
                            </div>
                          </div>
                        ) : (
                          <div key={item.id} className="flex justify-start">
                            <div
                              className={`max-w-[94%] rounded-2xl rounded-bl-sm border px-3 py-2 text-[11px] leading-relaxed ${
                                isLight
                                  ? "border-slate-200 bg-white text-slate-800 shadow-2xs"
                                  : "border-slate-700/80 bg-[#111f38] text-slate-100"
                              }`}
                            >
                              <div className="mb-1 flex items-center gap-1.5">
                                <span
                                  className={`h-2 w-2 shrink-0 rounded-full ${
                                    item.ok === false ? "bg-rose-500" : "bg-emerald-400"
                                  }`}
                                />
                                <span
                                  className={`rounded px-1.5 py-0.5 font-mono text-[9px] font-semibold uppercase ${
                                    isLight
                                      ? "bg-slate-100 text-slate-600"
                                      : "bg-slate-800 text-slate-300"
                                  }`}
                                >
                                  {item.provider ?? "ai"}
                                </span>
                              </div>
                              <p className="break-words">{item.text}</p>
                            </div>
                          </div>
                        )
                      )}
                    </div>
                  </div>
                ) : null}

                {/* Live SSE Progress Card */}
                {busy || progressEvents.length > 0 ? (
                  <div
                    data-testid="ai-progress-feed"
                    className={`rounded-xl border px-3 py-2 text-[10px] ${
                      isLight
                        ? "border-slate-800/80 bg-slate-900 text-slate-100 shadow-xs"
                        : "border-amber-400/25 bg-[#091121] text-slate-100"
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="inline-flex min-w-0 items-center gap-1.5 font-medium">
                        {busy ? (
                          <span className="relative flex h-3 w-3 shrink-0 items-center justify-center">
                            <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-[#FF9900]/50" />
                            <Loader2 className="relative h-3 w-3 animate-spin text-[#FF9900]" />
                          </span>
                        ) : latestProgress?.stage === "failed" ? (
                          <XCircle className="h-3.5 w-3.5 shrink-0 text-rose-400" />
                        ) : (
                          <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
                        )}
                        <span className="truncate">
                          {latestProgress
                            ? formatProgressText(latestProgress)
                            : `Running ${resolvedModel?.label ?? "AI"} AI pipeline...`}
                        </span>
                      </span>
                      {latestProgress && latestProgress.max_rounds > 0 ? (
                        <span className="shrink-0 rounded-md bg-slate-800 px-1.5 py-0.5 font-mono text-[9px] text-amber-300">
                          R{latestProgress.round}/{latestProgress.max_rounds}
                        </span>
                      ) : null}
                    </div>
                    {progressEvents.length > 1 ? (
                      <div className="mt-1.5 space-y-0.5 border-t border-slate-800 pt-1.5 text-[9px] text-slate-400">
                        {progressEvents.slice(-3, -1).map((ev, idx) => (
                          <div key={`${ev.stage}-${ev.round}-${idx}`} className="truncate">
                            · {formatProgressText(ev)}
                          </div>
                        ))}
                      </div>
                    ) : null}
                  </div>
                ) : null}

                {/* Proposal Diff & Validation Card */}
                {proposal ? (
                  <div
                    data-testid="ai-proposal-card"
                    className={`flex flex-col rounded-xl border p-3 shadow-xs ${
                      isLight
                        ? "border-slate-200 bg-white"
                        : "border-slate-700/80 bg-[#111f38]"
                    }`}
                  >
                    <div
                      className={`flex items-center justify-between gap-2 border-b pb-2 ${
                        isLight ? "border-slate-100" : "border-slate-700/70"
                      }`}
                    >
                      <span
                        className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[10px] font-bold ${
                          canCommit
                            ? isLight
                              ? "bg-emerald-100 text-emerald-800"
                              : "bg-emerald-500/20 text-emerald-300 ring-1 ring-emerald-400/35"
                            : isLight
                              ? "bg-rose-100 text-rose-800"
                              : "bg-rose-500/20 text-rose-300 ring-1 ring-rose-400/35"
                        }`}
                      >
                        {canCommit ? (
                          <CheckCircle2 className="h-3 w-3" />
                        ) : (
                          <XCircle className="h-3 w-3" />
                        )}
                        {proposal.status}
                      </span>
                      <span
                        className={`font-mono text-[10px] ${
                          isLight ? "text-slate-500" : "text-slate-400"
                        }`}
                      >
                        {proposal.provenance.provider_id} · {proposal.rounds_used}r
                      </span>
                    </div>

                    {diff ? (
                      <div className="mt-2.5 space-y-2">
                        {diffSummary ? (
                          <div
                            className={`text-[11px] font-semibold ${
                              isLight ? "text-slate-900" : "text-white"
                            }`}
                          >
                            {diffSummary}
                          </div>
                        ) : null}
                        {(diff.added_nodes?.length ||
                          diff.updated_nodes?.length ||
                          diff.deleted_nodes?.length ||
                          diff.added_containers?.length ||
                          diff.added_edges?.length) ? (
                          <div className="flex flex-wrap gap-1 font-mono text-[10px]">
                            {diff.added_nodes?.length ? (
                              <span
                                className={`rounded-md px-1.5 py-0.5 font-medium ${
                                  isLight
                                    ? "bg-emerald-50 text-emerald-700 ring-1 ring-emerald-200/80"
                                    : "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-400/30"
                                }`}
                              >
                                +{diff.added_nodes.length} nodes
                              </span>
                            ) : null}
                            {diff.updated_nodes?.length ? (
                              <span
                                className={`rounded-md px-1.5 py-0.5 font-medium ${
                                  isLight
                                    ? "bg-amber-50 text-amber-800 ring-1 ring-amber-200/80"
                                    : "bg-amber-500/15 text-amber-300 ring-1 ring-amber-400/30"
                                }`}
                              >
                                ~{diff.updated_nodes.length} nodes
                              </span>
                            ) : null}
                            {diff.deleted_nodes?.length ? (
                              <span
                                className={`rounded-md px-1.5 py-0.5 font-medium ${
                                  isLight
                                    ? "bg-rose-50 text-rose-700 ring-1 ring-rose-200/80"
                                    : "bg-rose-500/15 text-rose-300 ring-1 ring-rose-400/30"
                                }`}
                              >
                                -{diff.deleted_nodes.length} nodes
                              </span>
                            ) : null}
                            {diff.added_containers?.length ? (
                              <span
                                className={`rounded-md px-1.5 py-0.5 font-medium ${
                                  isLight
                                    ? "bg-emerald-50 text-emerald-700 ring-1 ring-emerald-200/80"
                                    : "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-400/30"
                                }`}
                              >
                                +{diff.added_containers.length} containers
                              </span>
                            ) : null}
                            {diff.added_edges?.length ? (
                              <span
                                className={`rounded-md px-1.5 py-0.5 font-medium ${
                                  isLight
                                    ? "bg-sky-50 text-sky-700 ring-1 ring-sky-200/80"
                                    : "bg-sky-500/15 text-sky-300 ring-1 ring-sky-400/30"
                                }`}
                              >
                                +{diff.added_edges.length} edges
                              </span>
                            ) : null}
                          </div>
                        ) : null}

                        {diff.has_destructive_deletes ? (
                          <div
                            className={`flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-[11px] font-medium ${
                              isLight
                                ? "bg-rose-50 text-rose-700 ring-1 ring-rose-200"
                                : "bg-rose-500/15 text-rose-200 ring-1 ring-rose-400/35"
                            }`}
                          >
                            <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                            Contains destructive deletes — review carefully.
                          </div>
                        ) : null}

                        {diffBullets.length > 0 ? (
                          <ul
                            className={`max-h-36 space-y-0.5 overflow-y-auto rounded-lg p-2 font-mono text-[10px] ${
                              isLight
                                ? "bg-slate-950 text-slate-200"
                                : "border border-slate-800 bg-[#070e1c] text-slate-200"
                            }`}
                          >
                            {diffBullets.map((line, i) => {
                              const trimmed = line.trim();
                              const color =
                                trimmed.startsWith("+") || trimmed.toLowerCase().includes("add")
                                  ? "text-emerald-400"
                                  : trimmed.startsWith("-") ||
                                      trimmed.toLowerCase().includes("delete")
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
                            className={`rounded px-1.5 py-0.5 font-mono ${
                              isLight
                                ? "bg-slate-100 text-slate-600"
                                : "bg-slate-800/90 text-slate-300"
                            }`}
                          >
                            R{tr.round}: {tr.error_count ?? 0} err
                            {tr.status ? ` (${tr.status})` : ""}
                          </span>
                        ))}
                      </div>
                    ) : null}

                    {proposal.validation && proposal.validation.issues.length > 0 ? (
                      <div className="mt-2.5 space-y-1">
                        <div
                          className={`text-[10px] font-semibold tracking-wider uppercase ${
                            isLight ? "text-slate-500" : "text-slate-400"
                          }`}
                        >
                          Validation ({proposal.validation.issues.length})
                        </div>
                        {proposal.validation.issues.slice(0, 6).map((iss, i) => (
                          <div
                            key={i}
                            className={`rounded-md px-2 py-1 text-[10px] ${
                              iss.severity === "error"
                                ? isLight
                                  ? "bg-rose-50 text-rose-800"
                                  : "bg-rose-500/15 text-rose-200"
                                : isLight
                                  ? "bg-amber-50 text-amber-800"
                                  : "bg-amber-500/15 text-amber-200"
                            }`}
                          >
                            <span className="font-mono font-bold">{iss.code}</span>: {iss.message}
                          </div>
                        ))}
                      </div>
                    ) : null}

                    {hasPreviewLayout && onToggleVisualPreview ? (
                      <button
                        type="button"
                        data-testid="toggle-visual-preview"
                        onClick={() => onToggleVisualPreview(!visualPreviewActive)}
                        className={`mt-2.5 flex w-full items-center justify-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[11px] font-semibold transition ${
                          visualPreviewActive
                            ? isLight
                              ? "border-emerald-300 bg-emerald-50 text-emerald-800 hover:bg-emerald-100"
                              : "border-emerald-400/40 bg-emerald-500/15 text-emerald-300 hover:bg-emerald-500/25"
                            : isLight
                              ? "border-slate-300 bg-slate-50 text-slate-700 hover:bg-slate-100"
                              : "border-slate-600/80 bg-[#0a1426] text-slate-300 hover:bg-slate-800"
                        }`}
                      >
                        {visualPreviewActive ? (
                          <Eye className="h-3.5 w-3.5" />
                        ) : (
                          <EyeOff className="h-3.5 w-3.5" />
                        )}
                        Visual Preview on Canvas: {visualPreviewActive ? "ON" : "OFF"}
                      </button>
                    ) : null}

                    <div className="mt-2.5 flex gap-1.5 pt-0.5">
                      <button
                        type="button"
                        disabled={!canCommit || busy}
                        onClick={onApproveCommit}
                        className="flex-1 rounded-lg bg-emerald-600 py-1.5 text-xs font-semibold text-white shadow-xs transition hover:bg-emerald-500 disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        Approve &amp; Commit
                      </button>
                      <button
                        type="button"
                        disabled={busy}
                        onClick={onDiscardProposal}
                        className={`rounded-lg border px-3 py-1.5 text-xs font-medium transition disabled:opacity-40 ${
                          isLight
                            ? "border-slate-300 bg-white text-slate-700 hover:bg-slate-50"
                            : "border-slate-600/80 bg-transparent text-slate-300 hover:bg-slate-800 hover:text-white"
                        }`}
                      >
                        Discard
                      </button>
                    </div>
                  </div>
                ) : null}
                <div ref={scrollEndRef} />
              </div>
            )}
          </div>

          {/* Zone 3 — Bottom Sticky Composer Dock */}
          <div
            className={`shrink-0 border-t px-3 pt-2.5 pb-2.5 ${
              isLight
                ? "border-slate-200/90 bg-slate-50/95"
                : "border-slate-700/75 bg-[#0a1426]/95"
            }`}
          >
            <form
              onSubmit={handleSubmit}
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
              className={`overflow-hidden rounded-2xl border transition ${
                isDraggingImage
                  ? isLight
                    ? "border-[#FF9900] bg-amber-50/70 ring-2 ring-[#FF9900]/40"
                    : "border-[#FF9900] bg-[#162745] ring-2 ring-[#FF9900]/45"
                  : isLight
                    ? "border-slate-200/95 bg-white shadow-sm focus-within:border-[#FF9900] focus-within:ring-1 focus-within:ring-[#FF9900]/25"
                    : "border-slate-700/80 bg-[#111f38] shadow-inner focus-within:border-[#FF9900]/75 focus-within:ring-1 focus-within:ring-[#FF9900]/30"
              }`}
            >
              <input
                ref={imageInputRef}
                type="file"
                accept=".png,.jpg,.jpeg,.webp"
                data-testid="ai-image-input"
                aria-label="Upload Diagram Image file"
                className="hidden"
                onChange={(e) => {
                  handleImageFile(e.target.files?.[0]);
                  e.target.value = "";
                }}
              />

              {/* Architecture Title input in Generate mode */}
              {mode === "generate" ? (
                <div
                  className={`border-b px-3 py-1.5 ${
                    isLight ? "border-slate-100" : "border-slate-700/70"
                  }`}
                >
                  <input
                    type="text"
                    aria-label="Architecture Title"
                    value={title}
                    onChange={(e) => setTitle(e.target.value)}
                    placeholder="Architecture Title"
                    className={`w-full bg-transparent text-[11px] font-medium focus:outline-none ${
                      isLight
                        ? "text-slate-800 placeholder:text-slate-400"
                        : "text-slate-100 placeholder:text-slate-500"
                    }`}
                  />
                </div>
              ) : null}

              {/* Attached Image Chip & Error Notices */}
              {attachedImage ? (
                <div
                  className={`flex items-center gap-2 border-b px-2.5 py-1.5 ${
                    isLight
                      ? "border-slate-100 bg-slate-50/80"
                      : "border-slate-700/70 bg-[#0a1426]/60"
                  }`}
                >
                  <img
                    src={attachedImage.previewUrl}
                    alt="Attached architecture diagram preview"
                    className={`h-8 w-8 shrink-0 rounded-md border object-cover ${
                      isLight ? "border-slate-200" : "border-slate-700"
                    }`}
                  />
                  <div className="min-w-0 flex-1">
                    <div
                      className={`truncate text-[11px] font-medium ${
                        isLight ? "text-slate-800" : "text-slate-100"
                      }`}
                    >
                      {attachedImage.fileName}
                    </div>
                    <div
                      data-testid="ai-image-meta"
                      className={`text-[10px] ${
                        isLight ? "text-slate-500" : "text-slate-400"
                      }`}
                    >
                      {attachedImage.width && attachedImage.height
                        ? `${attachedImage.width}×${attachedImage.height} · `
                        : ""}
                      {Math.max(1, Math.round(attachedImage.sizeBytes / 1024))} KiB ·{" "}
                      {attachedImage.attachment.mime_type}
                    </div>
                  </div>
                  <button
                    type="button"
                    aria-label="Clear attached image"
                    title="Remove image"
                    onClick={() => {
                      setAttachedImage(null);
                      setImageError(null);
                    }}
                    className={`rounded-md p-1 transition ${
                      isLight
                        ? "text-slate-400 hover:bg-slate-200/80 hover:text-slate-700"
                        : "text-slate-400 hover:bg-slate-800 hover:text-slate-100"
                    }`}
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>
              ) : null}

              {attachedImage?.width &&
              attachedImage.height &&
              attachedImage.width < 720 &&
              attachedImage.height < 500 ? (
                <p
                  data-testid="ai-image-lowres-warning"
                  className={`flex items-center gap-1.5 border-b px-3 py-1 text-[10px] ${
                    isLight
                      ? "border-amber-200/70 bg-amber-50/70 text-amber-800"
                      : "border-amber-500/25 bg-amber-500/10 text-amber-200"
                  }`}
                >
                  <AlertTriangle className="h-3 w-3 shrink-0 text-amber-500" />
                  <span>
                    Low-resolution image ({attachedImage.width}×{attachedImage.height}) — thin
                    arrows may be harder to trace; upload a sharper PNG/JPG for best results.
                  </span>
                </p>
              ) : null}

              {attachedImage &&
              resolvedModel &&
              (resolvedModel.provider === "ollama" || resolvedModel.provider === "bedrock") ? (
                <p
                  className={`border-b px-3 py-1 text-[10px] ${
                    isLight
                      ? "border-amber-200/70 bg-amber-50/70 text-amber-800"
                      : "border-amber-500/25 bg-amber-500/10 text-amber-200"
                  }`}
                >
                  Vision works best on OpenAI, Gemini, Anthropic Compatible, OpenAI Compatible, or
                  Mock.
                </p>
              ) : null}

              {imageError ? (
                <p
                  className={`border-b px-3 py-1 text-[10px] font-medium ${
                    isLight
                      ? "border-rose-200 bg-rose-50 text-rose-700"
                      : "border-rose-500/30 bg-rose-500/15 text-rose-200"
                  }`}
                >
                  {imageError}
                </p>
              ) : null}

              {/* Prompt Textarea */}
              <textarea
                ref={promptInputRef}
                aria-label="AI Prompt"
                rows={3}
                value={prompt}
                onChange={(e) => setPrompt(e.target.value)}
                onKeyDown={(e) => {
                  if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                    e.preventDefault();
                    submitProposal();
                  }
                }}
                placeholder={
                  isDraggingImage
                    ? "Drop PNG, JPEG, or WebP diagram image here..."
                    : mode === "generate"
                      ? "Describe the AWS architecture to generate (or drop a diagram image)..."
                      : "Describe AWS architecture changes (or drop a diagram image)..."
                }
                className={`block w-full resize-none bg-transparent px-3 pt-2.5 pb-1.5 text-xs leading-relaxed focus:outline-none ${
                  isLight
                    ? "text-slate-800 placeholder:text-slate-400"
                    : "text-slate-100 placeholder:text-slate-500"
                }`}
              />

              {/* Bottom Composer Toolbar */}
              <div
                className={`flex items-center justify-between gap-1.5 border-t px-2 py-1.5 ${
                  isLight
                    ? "border-slate-100 bg-slate-50/70"
                    : "border-slate-700/70 bg-[#0c162b]/85"
                }`}
              >
                <div className="flex min-w-0 flex-1 items-center gap-1">
                  <div className="relative min-w-0 flex-1">
                    <Cpu
                      className={`pointer-events-none absolute top-1/2 left-2 h-3 w-3 -translate-y-1/2 ${
                        isLight ? "text-slate-400" : "text-slate-400"
                      }`}
                    />
                    <select
                      aria-label="AI Model"
                      data-testid="ai-model-select"
                      value={resolvedModel?.key ?? ""}
                      onChange={(e) => {
                        if (e.target.value) onSelectModelKey(e.target.value);
                      }}
                      className={`w-full truncate rounded-lg border py-1 pr-1.5 pl-6 text-[11px] font-medium transition focus:border-[#FF9900] focus:outline-none ${
                        isLight
                          ? "border-slate-200 bg-white text-slate-800 hover:border-slate-300"
                          : "border-slate-700/80 bg-[#091121] text-slate-100 hover:border-slate-600"
                      }`}
                    >
                      {showBuiltinMock ? (
                        <option value="builtin:mock" className={optionClass}>
                          Mock (Offline)
                        </option>
                      ) : null}
                      {showBuiltinOllama ? (
                        <option value="builtin:ollama" className={optionClass}>
                          Ollama — llama3.1:8b (Local)
                        </option>
                      ) : null}
                      {sessionModels.map((m) => (
                        <option key={m.id} value={`profile:${m.id}`} className={optionClass}>
                          {m.model_id} · {m.provider_preset}
                        </option>
                      ))}
                      {!resolvedModel ? (
                        <option value="" disabled className={optionClass}>
                          No models — click + Models
                        </option>
                      ) : null}
                    </select>
                  </div>

                  <button
                    type="button"
                    data-testid="ai-open-models-btn"
                    aria-label="Configure AI Models"
                    title="Configure AI Models & Custom API Keys"
                    onClick={() => setActiveView("models")}
                    className={`inline-flex shrink-0 items-center gap-0.5 rounded-lg border px-1.5 py-1 text-[10px] font-semibold transition ${
                      isLight
                        ? "border-slate-200 bg-white text-slate-700 hover:border-[#FF9900] hover:bg-amber-50 hover:text-slate-900"
                        : "border-slate-700/80 bg-[#091121] text-slate-300 hover:border-[#FF9900]/70 hover:bg-slate-800 hover:text-white"
                    }`}
                  >
                    <Plus className="h-3 w-3 text-[#FF9900]" />
                    <span>Models</span>
                  </button>

                  <button
                    type="button"
                    aria-label="Upload Diagram Image"
                    title="Upload Diagram Image (PNG/JPG/WebP <= 4 MiB)"
                    onClick={() => imageInputRef.current?.click()}
                    className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border transition ${
                      attachedImage
                        ? isLight
                          ? "border-[#FF9900] bg-amber-50 text-[#FF9900]"
                          : "border-[#FF9900]/70 bg-amber-500/15 text-[#FF9900]"
                        : isLight
                          ? "border-slate-200 bg-white text-slate-500 hover:border-[#FF9900] hover:bg-amber-50 hover:text-[#FF9900]"
                          : "border-slate-700/80 bg-[#091121] text-slate-400 hover:border-[#FF9900]/70 hover:bg-slate-800 hover:text-[#FF9900]"
                    }`}
                  >
                    <ImagePlus className="h-3.5 w-3.5" />
                  </button>
                </div>

                <button
                  type="submit"
                  disabled={busy || !resolvedModel || (!prompt.trim() && !attachedImage)}
                  className="inline-flex shrink-0 items-center justify-center gap-1 rounded-lg bg-gradient-to-r from-[#FF9900] to-amber-500 px-2.5 py-1 text-[11px] font-semibold text-slate-950 shadow-xs transition hover:from-amber-400 hover:to-[#FF9900] disabled:cursor-not-allowed disabled:opacity-40"
                >
                  {busy ? (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  ) : (
                    <Sparkles className="h-3 w-3" />
                  )}
                  {mode === "generate" ? (
                    <>
                      <span className="sr-only">Generate Preview</span>
                      <span aria-hidden="true">Generate</span>
                    </>
                  ) : (
                    <>
                      <span className="sr-only">Propose Semantic Patch</span>
                      <span aria-hidden="true">Propose</span>
                    </>
                  )}
                </button>
              </div>
            </form>

            <p
              className={`mt-1.5 text-center text-[10px] ${
                isLight ? "text-slate-400" : "text-slate-500"
              }`}
            >
              Rust-validated · Diff preview before commit · Ctrl+Enter
            </p>
          </div>
        </div>
      )}
    </div>
  );
};

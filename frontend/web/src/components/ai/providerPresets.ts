/**
 * AI provider presets, starter prompt templates, and image/progress helpers.
 */

import type {
  AiImageAttachment,
  AiProgressEvent,
  ModelProtocol,
  SessionModelProfile
} from "../../api/types";

export interface ProviderPreset {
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

const OAI_COMP = "openai_compatible";
const CHAT_SUFFIX = "/v1/chat/completions";

type PresetTuple = readonly [
  "Popular" | "Custom",
  string,
  ModelProtocol,
  string,
  string,
  string,
  boolean,
  string?,
  string?
];

const RAW_PRESETS: readonly PresetTuple[] = [
  ["Popular", "OpenAI", "openai", "gpt-4.1-mini", `https://api.openai.com${CHAT_SUFFIX}`, "OpenAI API", true],
  ["Popular", "Google", "gemini", "gemini-2.5-flash", "https://generativelanguage.googleapis.com", "Gemini API", true],
  ["Popular", "OpenRouter", OAI_COMP, "anthropic/claude-3.7-sonnet", `https://openrouter.ai/api${CHAT_SUFFIX}`, "OpenRouter", true],
  ["Popular", "DeepSeek", OAI_COMP, "deepseek-chat", `https://api.deepseek.com${CHAT_SUFFIX}`, "DeepSeek", true],
  ["Popular", "Kimi", OAI_COMP, "kimi-k2-0711-preview", `https://api.moonshot.ai${CHAT_SUFFIX}`, "Moonshot", true],
  ["Popular", "MiniMax - International", OAI_COMP, "MiniMax-M1", `https://api.minimax.io${CHAT_SUFFIX}`, "MiniMax", true],
  ["Popular", "MiniMax - China", OAI_COMP, "MiniMax-M1", `https://api.minimaxi.com${CHAT_SUFFIX}`, "MiniMax CN", true],
  ["Popular", "Groq", OAI_COMP, "llama-3.3-70b-versatile", `https://api.groq.com/openai${CHAT_SUFFIX}`, "Groq API", true],
  ["Popular", "Ollama (Local)", "ollama", "llama3.1:8b", "http://127.0.0.1:11434/api/chat", "Local (no key)", false],
  ["Popular", "AWS Bedrock", "bedrock", "anthropic.claude-3-7-sonnet-20250219-v1:0", "", "Bedrock ID", true, undefined, "Optional endpoint"],
  ["Custom", "OpenAI Compatible", OAI_COMP, "", "", "HTTPS / localhost · /v1/chat/completions", false, "e.g. deepseek-chat", `https://api.example.com${CHAT_SUFFIX}`],
  ["Custom", "Anthropic Compatible", "anthropic_compatible", "claude-3-7-sonnet-20250219", "https://api.anthropic.com/v1/messages", "x-api-key · /v1/messages", true]
];

export const PROVIDER_PRESETS: readonly ProviderPreset[] = RAW_PRESETS.map(
  ([group, label, protocol, defaultModel, defaultBaseUrl, baseUrlHint, requiresKey, modelPlaceholder, baseUrlPlaceholder]) => ({
    group,
    label,
    protocol,
    defaultModel,
    modelPlaceholder: modelPlaceholder ?? defaultModel,
    defaultBaseUrl,
    baseUrlPlaceholder: baseUrlPlaceholder ?? defaultBaseUrl,
    baseUrlHint,
    requiresKey
  })
);

export const POPULAR_PRESETS = PROVIDER_PRESETS.filter((p) => p.group === "Popular");
export const CUSTOM_PRESETS = PROVIDER_PRESETS.filter((p) => p.group === "Custom");

const PROTOCOL_BADGES: Record<string, string> = {
  openai_compatible: "OpenAI Compat",
  anthropic_compatible: "Anthropic Compat",
  openai: "OpenAI",
  gemini: "Gemini",
  bedrock: "Bedrock",
  ollama: "Ollama",
  mock: "Mock"
};

export function formatProtocolBadge(protocol: ModelProtocol): string {
  return PROTOCOL_BADGES[protocol] ?? protocol;
}

export const MAX_IMAGE_BYTES = 4 * 1024 * 1024;
const ALLOWED_IMAGE_MIMES = new Set<AiImageAttachment["mime_type"]>([
  "image/png",
  "image/jpeg",
  "image/webp"
]);

export function resolveImageMime(file: File): AiImageAttachment["mime_type"] | null {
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

export const ASK_TEMPLATES = [
  { label: "Explain flow", subtitle: "Topology & traffic", prompt: "Summarize this AWS architecture." },
  { label: "Security & SPOF", subtitle: "Exposure & HA gaps", prompt: "Identify SPOFs and exposure risks." }
] as const;

export const errText = (err: unknown): string => (err instanceof Error ? err.message : String(err));

const STAGE_MESSAGES: Record<string, string> = {
  analyzing_spec: "Analyzing spec...",
  decomposing_blueprint: "Decomposing blueprint...",
  synthesizing_page: "Synthesizing page topology...",
  auditing_coverage: "Auditing coverage...",
  parsing: "Parsing patch...",
  validating: "Validating scopes...",
  rendering_preview: "Rendering preview...",
  ready: "Preview ready",
  failed: "Proposal failed"
};

export function formatProgressText(ev: AiProgressEvent): string {
  if (ev.stage === "retrying_provider") {
    if (ev.retry) {
      const { attempt, max_attempts, status_code, delay_ms } = ev.retry;
      return `Transient error${status_code ? ` (HTTP ${status_code})` : ""}, waiting to retry ${attempt}/${max_attempts} (${delay_ms >= 1000 ? `${Math.round(delay_ms / 1000)}s` : `${delay_ms}ms`})...`;
    }
    return ev.message?.trim() || `Retrying ${ev.provider} (${ev.round}/${ev.max_rounds})...`;
  }
  if (ev.message?.trim()) return ev.message;
  if (ev.stage === "calling_provider") return `Calling ${ev.provider}...`;
  if (ev.stage === "self_healing") return `Self-healing round ${ev.round}/${ev.max_rounds}...`;
  return STAGE_MESSAGES[ev.stage] ?? ev.stage;
}

export function pickNextVisibleModelKey(
  models: SessionModelProfile[],
  hidden: readonly string[]
): string {
  if (models.length > 0) return `profile:${models[0].id}`;
  if (!hidden.includes("builtin:mock")) return "builtin:mock";
  if (!hidden.includes("builtin:ollama")) return "builtin:ollama";
  return "";
}

export const GENERATE_TEMPLATES = [
  { label: "3-Tier HA Web", subtitle: "CF · ALB · ECS · RDS", title: "3-Tier HA Web App", prompt: "3-tier HA web app: CloudFront, WAF, ALB, ECS Fargate, Multi-AZ RDS, Redis, S3." },
  { label: "Serverless API", subtitle: "APIGW · Lambda · DDB", title: "Serverless AWS API", prompt: "Serverless API: CloudFront, API Gateway, Lambda, DynamoDB, Cognito, S3." },
  { label: "Event-Driven", subtitle: "EB · SQS · SNS", title: "Event-Driven Microservices", prompt: "Event-driven app: API Gateway, EventBridge, SQS, SNS, Lambda, DynamoDB, S3." },
  { label: "Data Lake", subtitle: "Kinesis · S3 · Glue", title: "AWS Serverless Data Lake", prompt: "Data lake: Kinesis, S3, Glue, Athena, QuickSight." }
] as const;

export const PATCH_TEMPLATES = [
  { label: "Add CloudFront + WAF", subtitle: "Edge CDN & WAF", prompt: "Add CloudFront and WAF in front of ingress." },
  { label: "Add Multi-AZ RDS", subtitle: "Private PostgreSQL", prompt: "Add Multi-AZ RDS PostgreSQL in private subnet and connect compute." },
  { label: "Add SQS + Worker", subtitle: "Queue & Lambda", prompt: "Add SQS and Lambda worker for async processing." },
  { label: "Add Redis Cache", subtitle: "ElastiCache", prompt: "Add ElastiCache Redis in private subnet connected to app tier." }
] as const;

export interface ResolvedModelTarget {
  key: string;
  provider: string;
  model?: string;
  modelProfileId?: string;
  label: string;
}

export function resolveModelSelection(
  selectedModelKey: string,
  sessionModels: readonly SessionModelProfile[],
  hiddenBuiltins: readonly string[]
): ResolvedModelTarget | null {
  const showMock = !hiddenBuiltins.includes("builtin:mock"), showOllama = !hiddenBuiltins.includes("builtin:ollama");
  const toTarget = (p: SessionModelProfile): ResolvedModelTarget => ({
    key: `profile:${p.id}`, provider: p.protocol, model: p.model_id, modelProfileId: p.id, label: `${p.model_id} · ${p.provider_preset}`
  });
  const mockTarget: ResolvedModelTarget = { key: "builtin:mock", provider: "mock", label: "Mock (Offline)" };
  const ollamaTarget: ResolvedModelTarget = { key: "builtin:ollama", provider: "ollama", model: "llama3.1:8b", label: "Ollama — llama3.1:8b (Local)" };
  const hit = selectedModelKey.startsWith("profile:") ? sessionModels.find((m) => m.id === selectedModelKey.slice(8)) : undefined;
  if (hit) return toTarget(hit);
  if (selectedModelKey === "builtin:ollama" && showOllama) return ollamaTarget;
  if (selectedModelKey === "builtin:mock" && showMock) return mockTarget;
  const ready = sessionModels.find((m) => m.has_api_key === true);
  return ready ? toTarget(ready) : showMock ? mockTarget : showOllama ? ollamaTarget : null;
}

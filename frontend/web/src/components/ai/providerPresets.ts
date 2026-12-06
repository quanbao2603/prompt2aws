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

export const PROVIDER_PRESETS: readonly ProviderPreset[] = [
  {
    group: "Popular",
    label: "OpenAI",
    protocol: "openai",
    defaultModel: "gpt-4.1-mini",
    modelPlaceholder: "gpt-4.1-mini",
    defaultBaseUrl: "https://api.openai.com/v1/chat/completions",
    baseUrlPlaceholder: "https://api.openai.com/v1/chat/completions",
    baseUrlHint: "OpenAI HTTPS API",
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
    baseUrlHint: "Google Gemini API",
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
    baseUrlHint: "OpenRouter gateway",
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
    baseUrlHint: "DeepSeek API",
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
    baseUrlHint: "Moonshot Kimi API",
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
    baseUrlHint: "MiniMax Global API",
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
    baseUrlHint: "MiniMax China API",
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
    baseUrlHint: "Groq LPU API",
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
    baseUrlHint: "Local Ollama (no key)",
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
    baseUrlHint: "Bedrock model ID",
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
    baseUrlHint: "HTTPS / localhost · /v1/chat/completions",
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
    baseUrlHint: "x-api-key + Vision · /v1/messages",
    requiresKey: true
  }
];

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

const STAGE_MESSAGES: Record<string, string> = {
  parsing: "Parsing semantic patch...",
  validating: "Validating AWS scopes...",
  rendering_preview: "Rendering preview...",
  ready: "Preview ready for approval",
  failed: "AI proposal failed"
};

export function formatProgressText(ev: AiProgressEvent): string {
  if (ev.stage === "retrying_provider") {
    if (ev.retry) {
      const { attempt, max_attempts, status_code, delay_ms } = ev.retry;
      const status = status_code ? ` (HTTP ${status_code})` : "";
      const delay = delay_ms >= 1000 ? `${Math.round(delay_ms / 1000)}s` : `${delay_ms}ms`;
      return `Transient error${status}, waiting to retry ${attempt}/${max_attempts} (${delay})...`;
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
  {
    label: "3-Tier HA Web",
    subtitle: "CloudFront · ALB · ECS · RDS",
    title: "3-Tier HA Web App",
    prompt: "3-tier HA web app in AWS Cloud + VPC: CloudFront, WAF, Public ALB, Private ECS Fargate, Multi-AZ RDS PostgreSQL, ElastiCache Redis, S3."
  },
  {
    label: "Serverless API",
    subtitle: "API GW · Lambda · DynamoDB",
    title: "Serverless AWS API",
    prompt: "Serverless AWS API: CloudFront, API Gateway, Lambda, DynamoDB, Cognito, and S3."
  },
  {
    label: "Event-Driven",
    subtitle: "EventBridge · SQS · SNS",
    title: "Event-Driven Microservices",
    prompt: "Event-driven AWS app: API Gateway, EventBridge, SQS, SNS, Lambda workers, DynamoDB, S3."
  },
  {
    label: "Data Lake",
    subtitle: "Kinesis · S3 · Glue · Athena",
    title: "AWS Serverless Data Lake",
    prompt: "Serverless AWS data lake: Kinesis, S3 raw/curated, Glue ETL, Athena, QuickSight."
  }
] as const;

export const PATCH_TEMPLATES = [
  {
    label: "Add CloudFront + WAF",
    subtitle: "Edge CDN & firewall",
    prompt: "Add CloudFront CDN and WAF in front of ingress."
  },
  {
    label: "Add Multi-AZ RDS",
    subtitle: "Private PostgreSQL DB",
    prompt: "Add Multi-AZ RDS PostgreSQL in private data subnet and connect compute."
  },
  {
    label: "Add SQS + Worker",
    subtitle: "Async queue & Lambda",
    prompt: "Add SQS queue and Lambda worker for async processing."
  },
  {
    label: "Add Redis Cache",
    subtitle: "ElastiCache for app tier",
    prompt: "Add ElastiCache Redis in private subnet connected to app tier."
  }
] as const;

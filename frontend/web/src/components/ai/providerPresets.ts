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

export const POPULAR_PRESETS = PROVIDER_PRESETS.filter((p) => p.group === "Popular");
export const CUSTOM_PRESETS = PROVIDER_PRESETS.filter((p) => p.group === "Custom");

export function formatProtocolBadge(protocol: ModelProtocol): string {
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

export function formatProgressText(ev: AiProgressEvent): string {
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

export const PATCH_TEMPLATES = [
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

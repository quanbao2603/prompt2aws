/**
 * Declarative AWS Node Posture Field Registry & Pure Metadata Codec (OCP / SRP).
 * Adding a new AWS service posture section requires ONLY adding a declarative
 * profile entry to `POSTURE_SERVICE_REGISTRY` with zero JSX component changes.
 */

import type { TopologyNode } from "../../api/types";

export type PostureFieldKind = "tristate" | "number" | "text" | "select";

export interface PostureFieldDef {
  key: string;
  label: string;
  kind: PostureFieldKind;
  options?: readonly string[];
  aliases?: readonly string[];
  placeholder?: string;
  integer?: boolean;
  min?: number;
  max?: number;
  allowedValues?: readonly number[];
}

export interface PostureServiceProfile {
  id: string;
  match: RegExp;
  exclude?: RegExp;
  fields: readonly PostureFieldDef[];
}

export type ParsedPostureValue =
  | { valid: true; value: unknown }
  | { valid: false };

const CLOUDWATCH_RETENTION_DAYS = [
  1, 3, 5, 7, 14, 30, 60, 90, 120, 150, 180, 365, 400, 545, 731, 1096, 1827, 2192, 2557, 2922, 3288, 3653
] as const;

export const POSTURE_SERVICE_REGISTRY: readonly PostureServiceProfile[] = [
  {
    id: "s3",
    match: /(?:^|[-_\s])s3(?:$|[-_\s])|simple-storage-service|aws_s3_bucket|aws::s3::bucket/i,
    fields: [
      { key: "public_access_block", label: "Block Public Access", kind: "tristate", aliases: ["block_public_access"] },
      { key: "encrypted", label: "Encryption at Rest", kind: "tristate", aliases: ["storage_encrypted", "kms_encrypted"] },
      { key: "lifecycle_enabled", label: "Lifecycle Policy", kind: "tristate", aliases: ["lifecycle_policy", "intelligent_tiering"] }
    ]
  },
  {
    id: "rds-cache",
    match: /rds|aurora|elasticache|redis|aws_db_instance|aws_rds_cluster/i,
    fields: [
      { key: "multi_az", label: "Multi-AZ Failover", kind: "tristate" },
      { key: "encrypted", label: "Encryption at Rest", kind: "tristate", aliases: ["storage_encrypted", "kms_encrypted"] },
      { key: "backup_retention_days", label: "Backup Retention (days)", kind: "number", integer: true, min: 0, aliases: ["backup_retention_period"], placeholder: "7" },
      { key: "publicly_accessible", label: "Publicly Accessible", kind: "tristate" }
    ]
  },
  {
    id: "dynamodb",
    match: /dynamodb|(?:^|[-_\s])ddb(?:$|[-_\s])/i,
    fields: [
      { key: "pitr_enabled", label: "Point-in-Time Recovery", kind: "tristate", aliases: ["point_in_time_recovery", "backup_enabled"] },
      { key: "encrypted", label: "Encryption at Rest", kind: "tristate", aliases: ["storage_encrypted", "kms_encrypted"] }
    ]
  },
  {
    id: "lambda",
    match: /lambda/i,
    exclude: /permission/i,
    fields: [
      { key: "has_dlq", label: "DLQ Configured", kind: "tristate", aliases: ["dlq_configured"] },
      { key: "invocation_type", label: "Invocation Type", kind: "select", options: ["sync", "async", "sqs"], aliases: ["invocation_mode", "trigger_mode"] }
    ]
  },
  {
    id: "cloudwatch-logs",
    match: /cloudwatch|log[-_]?group|aws::logs::loggroup/i,
    exclude: /alarm|event/i,
    fields: [
      { key: "retention_in_days", label: "Log Retention (days)", kind: "number", integer: true, min: 1, allowedValues: CLOUDWATCH_RETENTION_DAYS, aliases: ["log_retention_days", "retention_days", "RetentionInDays"], placeholder: "30" }
    ]
  },
  {
    id: "kms",
    match: /key-management-service|(?:^|[-_\s])kms(?:$|[-_\s])/i,
    fields: [
      { key: "key_rotation_enabled", label: "Auto Key Rotation", kind: "tristate", aliases: ["enable_key_rotation", "rotation_enabled"] }
    ]
  },
  {
    id: "cloudfront",
    match: /cloudfront/i,
    exclude: /origin-access-control|(?:^|[-_])oac(?:$|[-_])/i,
    fields: [
      { key: "oac_enabled", label: "Origin Access Control", kind: "tristate" },
      { key: "origin_access_control", label: "OAC ID / Name", kind: "text", aliases: ["origin_access_control_id", "oac_id"], placeholder: "oac-main" },
      { key: "waf_web_acl_id", label: "WAF WebACL ID", kind: "text", aliases: ["web_acl_id"], placeholder: "acl-prod" },
      { key: "https_only", label: "HTTPS / TLS Enforced", kind: "tristate", aliases: ["tls_enabled"] }
    ]
  },
  {
    id: "api-gateway",
    match: /api[-_]?gateway|apigw/i,
    exclude: /authorizer/i,
    fields: [
      { key: "authorizer_type", label: "Authorizer Type", kind: "select", options: ["JWT", "IAM", "COGNITO", "LAMBDA", "NONE"], aliases: ["authorization_type", "auth_type"] },
      { key: "throttling_rate_limit", label: "Throttle Rate (req/s)", kind: "number", min: 0, aliases: ["rate_limit"], placeholder: "100" },
      { key: "throttling_burst_limit", label: "Throttle Burst", kind: "number", integer: true, min: 0, aliases: ["burst_limit"], placeholder: "200" },
      { key: "waf_web_acl_id", label: "WAF WebACL ID", kind: "text", aliases: ["web_acl_id"], placeholder: "acl-prod" },
      { key: "waf_enabled", label: "AWS WAF Attached", kind: "tristate" }
    ]
  },
  {
    id: "bedrock",
    match: /bedrock/i,
    exclude: /guardrail/i,
    fields: [
      { key: "bedrock_guardrail_id", label: "Bedrock Guardrail ID", kind: "text", aliases: ["guardrail_id"], placeholder: "gr-prod" },
      { key: "invocation_logging_enabled", label: "Invocation Logging", kind: "tristate", aliases: ["model_invocation_logging_enabled"] },
      { key: "logging_destination", label: "Logging Destination", kind: "text", aliases: ["log_group_name", "log_destination_arn"], placeholder: "/aws/bedrock/logs" },
      { key: "max_tokens_budget", label: "Max Tokens Budget", kind: "number", integer: true, min: 1, aliases: ["token_budget", "monthly_token_budget", "budget_limit"], placeholder: "1000000" }
    ]
  },
  {
    id: "ssm",
    match: /systems-manager|parameter[-_]?store|(?:^|[-_\s])ssm(?:$|[-_\s])/i,
    fields: [
      { key: "parameter_type", label: "Parameter Type", kind: "select", options: ["SecureString", "String", "StringList"], aliases: ["type", "ssm_type"] },
      { key: "kms_key_id", label: "KMS Key ID (CMK)", kind: "text", aliases: ["key_id"], placeholder: "alias/app-secrets" }
    ]
  },
  {
    id: "load-balancer",
    match: /load-balanc|(?:^|[-_\s])(alb|nlb|elb)(?:$|[-_\s])|aws_lb\b|aws_alb\b/i,
    fields: [
      { key: "waf_enabled", label: "AWS WAF Attached", kind: "tristate" },
      { key: "waf_web_acl_id", label: "WAF WebACL ID", kind: "text", aliases: ["web_acl_id"], placeholder: "acl-prod" },
      { key: "https_only", label: "HTTPS / TLS Enforced", kind: "tristate", aliases: ["tls_enabled"] }
    ]
  },
  {
    id: "eventbridge",
    match: /eventbridge|event[-_ ]?(?:bus|rule)|aws_cloudwatch_event_rule/i,
    exclude: /alarm/i,
    fields: [
      { key: "delivery_dlq_arn", label: "Delivery DLQ ARN", kind: "text" },
      { key: "retry_attempts", label: "Retry Attempts", kind: "number", integer: true, min: 0 }
    ]
  },
  {
    id: "ec2-compute",
    match: /(?:^|[-_ ])ec2(?:$|[-_ ])|elastic-compute-cloud|aws_instance/i,
    fields: [
      { key: "desired_count", label: "Desired Count", kind: "number", integer: true, min: 0 },
      { key: "architecture", label: "Architecture", kind: "select", options: ["arm64", "x86_64"] }
    ]
  },
  {
    id: "iam",
    match: /(?:^|[-_\s])iam(?:$|[-_\s])|identity-and-access-management|aws_iam_/i,
    exclude: /authenticator|authorizer/i,
    fields: [{ key: "policy", label: "IAM Policy", kind: "text" }]
  },
  {
    id: "containers",
    match: /elastic-container-service|elastic-kubernetes-service|fargate|(?:^|[-_\s])(ecs|eks)(?:$|[-_\s])/i,
    fields: [
      { key: "az_count", label: "Availability Zones", kind: "number", integer: true, min: 1, placeholder: "2" },
      { key: "desired_count", label: "Desired Count", kind: "number", integer: true, min: 0, aliases: ["instance_count"], placeholder: "2" }
    ]
  }
];

const SECURITY_GROUP_POSTURE_FIELDS: readonly PostureFieldDef[] = [
  { key: "ingress_cidr", label: "Ingress CIDR", kind: "text", placeholder: "10.0.0.0/16" },
  { key: "ingress_port", label: "Ingress Port", kind: "number", integer: true, min: 1, max: 65535, placeholder: "443" }
];

export function resolveContainerPostureFields(kind?: string): readonly PostureFieldDef[] {
  return kind === "security_group" ? SECURITY_GROUP_POSTURE_FIELDS : [];
}

export function resolvePostureFields(
  node: TopologyNode,
  registry: readonly PostureServiceProfile[] = POSTURE_SERVICE_REGISTRY
): readonly PostureFieldDef[] {
  const probe = [
    node.catalog_ref?.slug,
    node.iac?.resource_type,
    node.catalog_ref?.slug ? "" : node.label
  ]
    .filter(Boolean)
    .join(" ");
  if (!probe) return [];
  const profile = registry.find((p) => p.match.test(probe) && (!p.exclude || !p.exclude.test(probe)));
  return profile?.fields ?? [];
}

export function readPostureMetadataValue(
  meta: Record<string, unknown> | undefined,
  field: PostureFieldDef
): unknown {
  if (!meta) return undefined;
  if (meta[field.key] !== undefined) return meta[field.key];
  for (const alias of field.aliases ?? []) {
    if (meta[alias] !== undefined) return meta[alias];
  }
  return undefined;
}

export function formatPostureInputValue(val: unknown, kind: PostureFieldKind): string {
  if (val === undefined || val === null) return "";
  if (kind === "tristate") {
    if (val === true || String(val).toLowerCase() === "true") return "true";
    if (val === false || String(val).toLowerCase() === "false") return "false";
    return "";
  }
  return String(val);
}

export function parsePostureInputValue(raw: string, field: PostureFieldDef): ParsedPostureValue {
  const { kind } = field;
  if (kind === "tristate") {
    if (raw === "") return { valid: true, value: undefined };
    if (raw === "true") return { valid: true, value: true };
    if (raw === "false") return { valid: true, value: false };
    return { valid: false };
  }
  if (kind === "select") {
    if (!raw) return { valid: true, value: undefined };
    return field.options?.includes(raw) ? { valid: true, value: raw } : { valid: false };
  }
  const trimmed = raw.trim();
  if (!trimmed) return { valid: true, value: undefined };
  if (kind === "number") {
    const parsed = Number(trimmed);
    const withinBounds =
      Number.isFinite(parsed) &&
      (field.min === undefined || parsed >= field.min) &&
      (field.max === undefined || parsed <= field.max);
    const validInteger = !field.integer || Number.isInteger(parsed);
    const allowedValue =
      !field.allowedValues || field.allowedValues.some((value) => value === parsed);
    return withinBounds && validInteger && allowedValue
      ? { valid: true, value: parsed }
      : { valid: false };
  }
  return { valid: true, value: trimmed };
}

export function applyPostureFieldUpdate(
  meta: Record<string, unknown> | undefined,
  field: PostureFieldDef,
  nextVal: unknown
): Record<string, unknown> | null {
  const prevVal = readPostureMetadataValue(meta, field);
  const hasLegacyAlias = (field.aliases ?? []).some((a) => meta?.[a] !== undefined);
  if (prevVal === nextVal && (nextVal !== undefined || !hasLegacyAlias)) {
    return null;
  }
  const nextMeta: Record<string, unknown> = { ...(meta ?? {}) };
  for (const alias of field.aliases ?? []) delete nextMeta[alias];
  if (nextVal === undefined) delete nextMeta[field.key];
  else nextMeta[field.key] = nextVal;
  return nextMeta;
}

export function buildPostureDraftMap(
  meta: Record<string, unknown> | undefined,
  fields: readonly PostureFieldDef[]
): Record<string, string> {
  const drafts: Record<string, string> = {};
  for (const field of fields) {
    if (field.kind === "number" || field.kind === "text") {
      drafts[field.key] = formatPostureInputValue(readPostureMetadataValue(meta, field), field.kind);
    }
  }
  return drafts;
}

export function countConfiguredPostureFields(
  meta: Record<string, unknown> | undefined,
  fields: readonly PostureFieldDef[]
): number {
  let count = 0;
  for (const field of fields) {
    if (formatPostureInputValue(readPostureMetadataValue(meta, field), field.kind) !== "") {
      count += 1;
    }
  }
  return count;
}

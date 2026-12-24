/**
 * Structured AWS Architecture Brief starter templates (`ADR-014` & IAM hygiene).
 * Bucketed into `workspace-overlays` (lazy chunk) — never import into `ai-drawer` or `app-core`.
 */

export interface SpecTemplate {
  id: string;
  label: string;
  title: string;
  prompt: string;
}

const H = [
  "## System Goal & Scope",
  "## Trust Boundaries & Containers",
  "## AWS Services & Roles",
  "## Directed Data & Control Flows",
  "## IAM & Security Guardrails",
  "## Explicit Non-Goals"
] as const;

const tpl = (id: string, label: string, parts: readonly [string, string, string, string, string, string]): SpecTemplate => ({
  id,
  label,
  title: label,
  prompt: H.map((h, i) => `${h}\n${parts[i]}`).join("\n\n")
});

export const SPEC_TEMPLATES: readonly SpecTemplate[] = [
  tpl("serverless-event-api", "Serverless Event-Driven API", [
    "Serverless REST & webhook API.",
    "External -> AWS Cloud (us-east-1)",
    "CloudFront, WAF, API Gateway, Cognito, API/Worker Lambda, EventBridge, SQS/DLQ, DynamoDB, S3, CloudWatch",
    "Users -> CF -> WAF -> APIGW -> Lambda -> DDB & EB -> SQS -> Worker -> S3/DDB",
    "Scoped Lambda IAM, KMS SSE, SQS DLQ",
    "No EC2, NAT, EKS, or RDS"
  ]),
  tpl("three-tier-vpc-web", "3-Tier Multi-AZ VPC Web App", [
    "Multi-AZ 3-tier web app.",
    "External -> AWS Cloud (us-east-1) -> VPC (Public/Private Subnets, 2 AZs)",
    "Route 53, CloudFront, WAF, ALB, ECS Fargate, ElastiCache Redis, Aurora PostgreSQL, Secrets Manager, S3, CloudWatch",
    "Users -> R53 -> CF -> WAF -> ALB -> ECS -> Redis & Aurora & Secrets Manager",
    "Separate ECS IAM roles, private DB subnets, TLS 1.3 + KMS",
    "No public DBs or SSH bastions"
  ]),
  tpl("genai-bedrock-rag", "GenAI Bedrock RAG Assistant", [
    "Enterprise RAG over private S3 docs.",
    "External -> AWS Cloud (us-east-1)",
    "CloudFront, WAF, Cognito, API Gateway, Ingestion/Query Lambda, S3, OpenSearch Serverless, Amazon Bedrock, DynamoDB, KMS, CloudWatch",
    "Admins -> S3 -> Lambda -> Bedrock -> OpenSearch; Users -> CF -> APIGW -> Query Lambda -> OpenSearch -> Bedrock",
    "Scoped Bedrock IAM, KMS CMK, Bedrock Guardrails",
    "No GPU EC2 or public vector index"
  ]),
  tpl("aws-self-healing-agent", "AWS Self-Healing Incident Agent", [
    "CloudWatch triage with human approval gate.",
    "External -> AWS Cloud (us-east-1)",
    "CloudWatch Alarms, EventBridge, Step Functions, Diagnostics/Remediation Lambda, Bedrock, SSM, SNS, DynamoDB, KMS",
    "CW -> EB -> Step Functions -> Diagnostics Lambda -> Bedrock -> SNS -> Engineers (approve) -> Remediation Lambda -> SSM/DDB",
    "Split Diagnostics vs Remediation IAM roles, KMS audit",
    "No unapproved auto-remediation or SSH"
  ])
];

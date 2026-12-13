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
    "Low-ops serverless REST & webhook API processing sync ingress and async domain events.",
    "- External Zone: Users & Webhook Publishers (outside AWS Cloud)\n- AWS Cloud / Primary Region (us-east-1): serverless managed tier (no custom VPC or NAT Gateway)",
    "- CloudFront + WAF: edge TLS & rate limiting\n- API Gateway + Cognito: authenticated HTTP ingress\n- Lambda (API & Worker): stateless compute\n- EventBridge + SQS (+ DLQ): event bus & buffered queue\n- DynamoDB + S3 + CloudWatch: operational state, payload archive & telemetry",
    "- Users -> CloudFront -> WAF -> API Gateway (Cognito JWT) -> API Lambda\n- API Lambda -> DynamoDB (read/write) & EventBridge (publish events)\n- EventBridge -> SQS -> Worker Lambda -> S3 (write archive) & DynamoDB (update)\n- API Lambda & Worker Lambda -> CloudWatch (logs/metrics)",
    "- Scoped least-privilege IAM execution roles per Lambda ARN; KMS SSE on S3/SQS/DynamoDB; SQS DLQ.",
    "- No EC2, NAT Gateway, EKS, or relational RDS."
  ]),
  tpl("three-tier-vpc-web", "3-Tier Multi-AZ VPC Web App", [
    "High-availability 3-tier containerized web app across 2 AZs with cache and relational DB.",
    "- External Zone: Web Browsers (outside AWS Cloud)\n- AWS Cloud / Primary Region (us-east-1) -> Production VPC: Public Subnets (ALB) & Private App/Data Subnets (AZ-a, AZ-b)",
    "- Route 53 + CloudFront + WAF: DNS, edge caching & L7 firewall\n- ALB + ECS Fargate: multi-AZ load balancing & stateless containers\n- ElastiCache Redis + Aurora PostgreSQL Multi-AZ: cache & primary SQL store\n- Secrets Manager + S3 + CloudWatch: secret rotation, assets & observability",
    "- Browsers -> Route 53 -> CloudFront -> WAF -> ALB -> ECS Fargate\n- ECS Fargate -> ElastiCache Redis (read/write) & Aurora PostgreSQL (SQL read/write)\n- ECS Fargate -> Secrets Manager (read DB creds) & CloudWatch (write logs/metrics)",
    "- Separate ECS Task Execution Role vs scoped Task Role (no wildcard IAM); private data subnets; TLS 1.3 + KMS at rest.",
    "- No public DB endpoints, SSH bastions, Kinesis, or Redshift."
  ]),
  tpl("genai-bedrock-rag", "GenAI Bedrock RAG Assistant", [
    "Enterprise RAG assistant answering user queries grounded on private S3 knowledge documents.",
    "- External Zone: End Users & Knowledge Admins (outside AWS Cloud)\n- AWS Cloud / Primary Region (us-east-1): managed AI, vector index & serverless APIs",
    "- CloudFront + WAF + Cognito: edge protection & auth\n- API Gateway + Lambda (Ingestion & Query): indexing & orchestration\n- S3 + OpenSearch Serverless: document corpus & vector index\n- Amazon Bedrock: embeddings & Converse FM with Guardrails\n- DynamoDB + KMS + CloudWatch: session history, CMK & audit telemetry",
    "- Ingestion: Admins -> S3 -> Ingestion Lambda -> Bedrock (embeddings) -> OpenSearch Serverless (write vectors)\n- Query: Users -> CloudFront -> WAF -> API Gateway (Cognito) -> Query Lambda -> OpenSearch (read top-k) -> Bedrock (grounded answer)\n- Query Lambda -> DynamoDB (read/write sessions) & CloudWatch (audit logs)",
    "- Least-privilege IAM restricting bedrock:InvokeModel to approved model ARNs; KMS CMK encryption; Bedrock Guardrails PII/injection filter.",
    "- No self-hosted GPU EC2 clusters, SageMaker training, or public vector index."
  ]),
  tpl("aws-self-healing-agent", "AWS Self-Healing Incident Agent", [
    "Automated CloudWatch alarm triage and human-approval-gated remediation workflow.",
    "- External Zone: On-Call Engineers & ChatOps (outside AWS Cloud)\n- AWS Cloud / Primary Region (us-east-1): event-driven orchestration & governance boundary",
    "- CloudWatch Alarms + EventBridge: detection & event routing\n- Step Functions: stateful triage & approval gate\n- Lambda (Diagnostics & Remediation): read-only collector & bounded executor\n- Amazon Bedrock + Systems Manager (SSM): root-cause brief & runbook execution\n- SNS + DynamoDB + KMS: approval alerts, immutable audit ledger & encryption",
    "- CloudWatch Alarm -> EventBridge -> Step Functions -> Diagnostics Lambda\n- Diagnostics Lambda -> CloudWatch (read logs/metrics) & Bedrock (summarize) -> SNS -> On-Call Engineers\n- Engineers (approve) -> Step Functions -> Remediation Lambda -> Systems Manager (runbook) -> DynamoDB (read/write audit)",
    "- Split read-only Diagnostics Role from approval-gated Remediation Role; mandatory human approval token; KMS-encrypted DynamoDB audit log.",
    "- No unapproved destructive auto-remediation (IAM/RDS/VPC delete) and no SSH access."
  ])
];

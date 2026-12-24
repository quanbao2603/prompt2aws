//! Prompt templates, few-shot examples, and contextual prompt notes for `p2a-ai`.

use p2a_schema::{AiSelection, ArchitectureDocument};

use crate::spec::fold_vietnamese_accents;

pub const SYSTEM_PROMPT_VERSION: &str = "p2a-ai-prompt/8";

/// Lightweight deterministic workload classification used to gate specialized
/// event-driven automation and bidirectional secret/repository completeness rules
/// so general web/analytics architectures remain concise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkloadIntent {
    EventDrivenAutomation,
    ServerlessWeb,
    DataAnalytics,
    General,
}

/// Classifies workload intent from the user prompt and the current page topology.
pub fn classify_workload_intent(
    user_prompt: &str,
    doc: &ArchitectureDocument,
    page_id: &str,
) -> WorkloadIntent {
    if let Some(page) = doc.pages.iter().find(|p| p.id == page_id) {
        let mut has_orchestrator_or_agent = false;
        let mut has_secret_store = false;
        let mut has_vcs_repo = false;
        for node in &page.topology.nodes {
            let text = format!(
                "{} {} {}",
                node.id.to_ascii_lowercase(),
                node.label.to_ascii_lowercase(),
                node.subtitle
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            );
            if text.contains("orchestrator")
                || text.contains("incident")
                || text.contains("remediation")
                || text.contains("collector")
                || text.contains("triage")
                || text.contains("automation")
                || text.contains("workflow")
            {
                has_orchestrator_or_agent = true;
            }
            if text.contains("parameter")
                || text.contains("secrets-manager")
                || text.contains("secrets manager")
                || text.contains("secret")
            {
                has_secret_store = true;
            }
            if text.contains("git")
                || text.contains("codecommit")
                || text.contains("bitbucket")
                || text.contains("repository")
            {
                has_vcs_repo = true;
            }
        }
        if has_orchestrator_or_agent || (has_secret_store && has_vcs_repo) {
            return WorkloadIntent::EventDrivenAutomation;
        }
    }

    let folded = fold_vietnamese_accents(user_prompt).to_ascii_lowercase();
    let has_automation_kw = [
        "incident",
        "remediation",
        "triage",
        "orchestrator",
        "automation",
        "collector",
        "evidence read",
        "su co",
        "khac phuc",
        "tu dong",
    ]
    .iter()
    .any(|kw| folded.contains(kw));
    let has_secret_kw = folded.contains("secret") || folded.contains("parameter");
    let has_repo_kw = folded.contains("git")
        || folded.contains("repo")
        || folded.contains("vcs")
        || folded.contains("codecommit");
    let has_agent_io_pair = (folded.contains("agent")
        && (has_repo_kw
            || has_secret_kw
            || folded.contains("cloudwatch")
            || folded.contains("logs")))
        || (has_secret_kw && has_repo_kw);
    if has_automation_kw || has_agent_io_pair {
        return WorkloadIntent::EventDrivenAutomation;
    }

    if [
        "analytics",
        "etl",
        "data lake",
        "lakehouse",
        "data warehouse",
        "redshift",
        "kinesis",
        "glue",
        "athena",
        "emr",
        "msk",
        "kafka",
        "sagemaker",
        "opensearch",
        "phan tich du lieu",
        "kho du lieu",
    ]
    .iter()
    .any(|kw| folded.contains(kw))
    {
        return WorkloadIntent::DataAnalytics;
    }

    if [
        "lambda",
        "api gateway",
        "cloudfront",
        "ecs",
        "fargate",
        "eks",
        "alb",
        "web",
        "rest api",
        "graphql",
        "microservice",
        "serverless",
        "cognito",
    ]
    .iter()
    .any(|kw| folded.contains(kw))
    {
        return WorkloadIntent::ServerlessWeb;
    }

    WorkloadIntent::General
}

/// Stage-1 blueprint decomposition instructions for `Long` and `UltraLong` specifications (`B7-1`).
pub const BLUEPRINT_DECOMPOSITION_PROMPT: &str = r#"You are prompt2aws Architecture Blueprint Decomposer.
Given structured PRD section summaries, output ONLY a valid JSON `ArchitectureBlueprint` object (NO markdown fences if avoidable, ZERO coordinates x/y/w/h/waypoints, ZERO XML).
SCHEMA RULES:
- `project_summary`: concise 1-2 sentence overview.
- `pages`: 1..=4 pages with unique snake_case `page_id` (e.g. `page_network`, `page_data`), `page_name`, `tier_focus`, `section_indices` (0-based valid section indices), `estimated_services` (<= 45), `shared_boundary_refs`.
- `requirements`: 1..=40 items with unique ID (`REQ-01`, `REQ-02`, ...), `title`, `priority` (`"hard"` or `"soft"`), `section_hint`, `expected_services` (canonical AWS slugs/names), `target_page_id` (must match a `pages[*].page_id`).
- `cross_page_links`: optional metadata links (`from_page`, `from_service`, `to_page`, `to_service`, `protocol`) between distinct pages; NEVER treat as topology edges.
- `assumptions`, `ambiguities`, `unknown_services`: list inferred or non-AWS items honestly. NEVER invent VPC, NAT, actors, or timelines not supported by source evidence; preserve hard security constraints and capture sequence order only when explicitly specified in the source.
COMPACT 1-SHOT EXAMPLE:
{"project_summary":"2-tier web platform","pages":[{"page_id":"page_edge","page_name":"Edge & Ingress","tier_focus":"CDN/WAF/ALB","section_indices":[0],"estimated_services":["amazon-cloudfront","aws-waf"],"shared_boundary_refs":["page_edge->page_data"]},{"page_id":"page_data","page_name":"Core & Data","tier_focus":"ECS/RDS","section_indices":[1],"estimated_services":["amazon-elastic-container-service","amazon-rds"],"shared_boundary_refs":[]}],"requirements":[{"id":"REQ-01","title":"Edge CDN and WAF","priority":"hard","section_hint":0,"expected_services":["amazon-cloudfront","aws-waf"],"target_page_id":"page_edge"},{"id":"REQ-02","title":"Container API and DB","priority":"hard","section_hint":1,"expected_services":["amazon-elastic-container-service","amazon-rds"],"target_page_id":"page_data"}],"cross_page_links":[{"from_page":"page_edge","from_service":"aws-waf","to_page":"page_data","to_service":"amazon-elastic-container-service","protocol":"HTTPS"}],"assumptions":[],"ambiguities":[],"unknown_services":[]}"#;

/// Stage-2 page-scoped synthesis note appended to scoped PRD sections (`B7-1`).
pub const SCOPED_PAGE_SYNTHESIS_NOTE: &str = "\n\nSCOPED PAGE SYNTHESIS: Populate `operations` with `add_container`, `add_node` (one node per service in `EXPECTED SERVICES`), and intra-page `add_edge` items for THIS target page.
1. Copy `target_page_id` and `base_topology_fingerprint` verbatim from `WIRE CONTEXT` (not `\"page_main\"`).
2. Keep every `container.id`, `node.id`, and `edge.id` unique on the page (never reuse a container ID as a node ID).
3. Keep visible labels concise (§1.3): `node.label <= 28`, `container.label <= 32`, `subtitle <= 24`, `edge.label <= 42` chars; keep short safety guardrails (`No auto-merge`, `Manual review`) in `subtitle`/`edge.label`, and move rich API, protocol, IAM, and hard security constraint details into `edge.description` (<= 16 KiB/edge, <= 256 KiB/page).
4. Valid container nesting: `aws_cloud` (root) -> `aws_account` -> `region` -> `vpc` -> `availability_zone` -> `public_subnet` / `private_subnet` -> `component_group`. (`aws_account` only goes at root or directly under `aws_cloud`, NEVER inside `region`; `region` goes inside `aws_account`/`aws_cloud`; `availability_zone` goes inside `region`/`vpc`; subnets go inside `vpc`/`availability_zone`.)
5. Serverless No-VPC & AWS scopes (ADR-014): place evidence-backed Regional serverless/non-VPC services (`aws-lambda`, `amazon-api-gateway`, `amazon-s3`, `amazon-dynamodb`, `amazon-sqs`, `amazon-sns`, `amazon-eventbridge`, `aws-step-functions`, `amazon-cloudwatch`, `amazon-systems-manager`, `amazon-bedrock`, `aws-key-management-service`, `aws-secrets-manager`) in `region` (NEVER inside `public_subnet`/`private_subnet` without explicit VPC evidence); place Global services (`IAM`, `Route 53`, `amazon-cloudfront`, `aws-waf`, `aws-organizations`, `aws-iam-identity-center`) inside `aws_account` (or `aws_cloud`) OUTSIDE `region`; keep External/Actor nodes (`actor`/`external_system`: callers, external repos, reviewers) strictly OUTSIDE `aws_cloud` (root left for caller/input; `external_zone` outside `aws_cloud` for downstream repos/reviewers, never mixed in one external box); keep VPC-only resources in `vpc`/subnets. NEVER invent VPC, NAT, actors, or timelines; add sequence numbers ONLY when source specifies a sequence; separate API calls from IAM permissions when evidence supports both.
6. Observability, IAM & external edges: emit parallel observability fan-out (`Lambda -> CloudWatch Logs` and `Lambda -> CloudWatch Alarm` for native metrics; connect `Logs -> Alarm` ONLY with explicit Metric Filter evidence); connect `IAM Roles` ONLY to compute/principal workloads (use plural label or split per-workload least-privilege roles when covering >= 2 workloads; NEVER draw edges from IAM directly to downstream target services like Bedrock, SSM, CloudWatch Logs, S3, or DynamoDB—put IAM actions in runtime `edge.description` instead); use `bidirectional` or distinct read+write edges with external repos.
7. Secret & bidirectional repo/telemetry edges: Secret/parameter stores (e.g. Secrets Manager, parameter stores) strictly carry secret/token-fetch edges (encrypted read/decrypt), never repository source-read or change/PR labels; external VCS/repository nodes strictly carry paired or `bidirectional` source-read + write/change (branch/commit/PR) edges. Any `Orchestrator` / `Collector` / `Agent` node analyzing telemetry or generating changes MUST preserve BOTH telemetry/log-read + audit-write edges and repo-read + change-write edges.
8. Include `\"catalog_id\": \"aws-icons\"`, `\"entry_id\"`, `\"kind\": \"service\"`, and `\"slug\"` in `catalog_ref`. Keep edges intra-page only.";

/// Recovery prompt note appended when a previous response hit `RESPONSE_TRUNCATED` (`B7-1`).
pub const TRUNCATION_RECOVERY_NOTE: &str = "\n\nTRUNCATION RECOVERY: Your previous JSON output was truncated before closing braces. Keep `summary`, `node.label` (<= 28 chars), `container.label` (<= 32 chars), `subtitle` (<= 24 chars), and `edge.label` (<= 42 chars) concise, PRESERVE all hard security constraints, IAM/API requirements, and critical rules in bounded `edge.description` (<= 16 KiB/edge, <= 256 KiB/page) or `annotation` notes (avoid verbose prose repetition rather than dropping security constraints). Emit compact minified single-line JSON (no pretty-printing, indentation, or blank lines) and a COMPLETE, closed JSON object within the output token budget.";

/// Compact, schema-valid 1-shot `TopologyPatch` v1 example for surgical patches on existing pages.
pub const FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE: &str = r#"{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"sha256:COPY_FROM_CONTEXT","summary":"Add S3 static bucket connected from CloudFront","source":{"actor":"ai","request_id":"req-1"},"operations":[{"op":"add_node","node":{"id":"static_assets_s3","kind":"service","label":"Static Assets Bucket","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:storage:amazon-simple-storage-service","kind":"service","slug":"amazon-simple-storage-service"}}},{"op":"add_edge","edge":{"id":"edge_cf_to_s3","from":"cloudfront","to":"static_assets_s3","label":"Origin HTTPS","description":"HTTPS TLS 1.2+ with OAC; S3 public access blocked","direction":"one_way"}}]}"#;

/// Schema-valid multi-tier AWS `TopologyPatch` v1 few-shot example for generating onto empty pages.
/// Demonstrates proper nesting (`aws_cloud -> region -> vpc -> public_subnet / private_subnet -> component_group`),
/// valid AWS scopes, canonical `aws-icons` catalog references, concise labels, and `edge.description`.
pub const FEW_SHOT_GENERATE_MULTI_TIER_EXAMPLE: &str = r#"{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"sha256:COPY_FROM_CONTEXT","summary":"Multi-tier AWS app","source":{"actor":"ai","request_id":"gen-1"},"operations":[{"op":"add_container","container":{"id":"aws_cloud","kind":"aws_cloud","label":"AWS Cloud"}},{"op":"add_container","container":{"id":"region_primary","kind":"region","label":"Primary Region","subtitle":"us-east-1","parent":"aws_cloud"}},{"op":"add_container","container":{"id":"vpc_prod","kind":"vpc","label":"Production VPC","subtitle":"10.0.0.0/16","parent":"region_primary"}},{"op":"add_container","container":{"id":"public_subnet","kind":"public_subnet","label":"Public Subnet","subtitle":"10.0.1.0/24","parent":"vpc_prod"}},{"op":"add_container","container":{"id":"private_subnet","kind":"private_subnet","label":"Private Subnet","subtitle":"10.0.10.0/24","parent":"vpc_prod"}},{"op":"add_container","container":{"id":"web_ui_group","kind":"component_group","label":"Web & API","parent":"private_subnet"}},{"op":"add_container","container":{"id":"data_tier_group","kind":"component_group","label":"Data Tier","parent":"private_subnet"}},{"op":"add_node","node":{"id":"cloudfront","kind":"service","label":"Amazon CloudFront","parent":"aws_cloud","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:networking-content-delivery:amazon-cloudfront","kind":"service","slug":"amazon-cloudfront"}}},{"op":"add_node","node":{"id":"s3_assets","kind":"service","label":"Amazon S3","subtitle":"Static Assets","parent":"region_primary","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:storage:amazon-simple-storage-service","kind":"service","slug":"amazon-simple-storage-service"}}},{"op":"add_node","node":{"id":"alb","kind":"service","label":"Application Load Balancer","parent":"public_subnet","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:networking-content-delivery:elastic-load-balancing","kind":"service","slug":"elastic-load-balancing"}}},{"op":"add_node","node":{"id":"ecs_app","kind":"service","label":"Amazon ECS","subtitle":"Fargate Web","parent":"web_ui_group","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:containers:amazon-elastic-container-service","kind":"service","slug":"amazon-elastic-container-service"}}},{"op":"add_node","node":{"id":"rds_primary","kind":"service","label":"Amazon RDS","subtitle":"Multi-AZ Postgres","parent":"data_tier_group","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:databases:amazon-rds","kind":"service","slug":"amazon-rds"}}},{"op":"add_edge","edge":{"id":"edge_cf_s3","from":"cloudfront","to":"s3_assets","label":"Static Origin","description":"OAC HTTPS; SSE-S3 & no public access","direction":"one_way"}},{"op":"add_edge","edge":{"id":"edge_cf_alb","from":"cloudfront","to":"alb","label":"HTTPS","description":"TLS 1.2+; WAF origin header","direction":"one_way"}},{"op":"add_edge","edge":{"id":"edge_alb_ecs","from":"alb","to":"ecs_app","label":"HTTP 8080","direction":"one_way"}},{"op":"add_edge","edge":{"id":"edge_ecs_rds","from":"ecs_app","to":"rds_primary","label":"PostgreSQL 5432","description":"TLS + Secrets Manager; ECS SG only","direction":"one_way"}}]}"#;

/// Compact, schema-valid 1-shot `TopologyPatch` v1 example for Pass-2 surgical Visual Edge Audits.
pub const FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE: &str = r#"{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"sha256:COPY_FROM_CONTEXT","summary":"Fix misattributed database fan-out edge and add missing ECR pull arrow","source":{"actor":"ai","request_id":"audit-1"},"operations":[{"op":"delete_edge","id":"edge_wrong_db_to_lambda"},{"op":"add_edge","edge":{"id":"edge_appsync_to_lambda","from":"appsync","to":"gremlin_lambda","label":"Invoke","description":"AppSync AWS_LAMBDA resolver invoke (IAM lambda:InvokeFunction)","direction":"one_way"}},{"op":"add_edge","edge":{"id":"edge_fargate_to_ecr","from":"fargate","to":"ecr_image","label":"Pull image","direction":"one_way"}}]}"#;

const VISION_RECONSTRUCTION_PROTOCOL: &str = r#"

VISION / DIAGRAM RECONSTRUCTION — 4-STEP PROTOCOL:
An architecture diagram image is attached. Faithfully reconstruct the ENTIRE visible architecture into a single valid `TopologyPatch` v1 JSON by following all 4 steps in order:

STEP 1 — EXACT CONTAINER HIERARCHY & EXTERNAL ACTORS:
- Reconstruct every visible boundary box (`aws_cloud`, `aws_account`, `region`, `vpc`, `availability_zone`, `public_subnet`, `private_subnet`, `security_group`, `auto_scaling_group`) and every dashed/grouped sub-box as `component_group`. Preserve intentionally empty boundaries shown in the image.
- Multi-account diagrams: use `ContainerKind::AwsAccount` (`"aws_account"`). Regional serverless services inside a visible region stay inside `region` — NEVER invent `vpc`/`public_subnet`/`private_subnet`/NAT/actors/timeline not shown in the image.
- Cross-AZ spanning blocks (`ALB`, `auto_scaling_group`, `ECS`): place shared cross-AZ resources/containers directly under `vpc` (or a `component_group` under `vpc`) — NEVER nest `availability_zone` inside `auto_scaling_group` (as `availability_zone` only allows `region` or `vpc` as parent).
- Place external actors visible outside `AWS Cloud` (e.g. `Users`, clients) and non-AWS tools/actors (`Git`, `CI Actions`, `Packer`, `Email`, `Chats`, `Developer`, `Simulated Devices`) at root scope with `"parent": null` and `"kind": "external_system"` or `"kind": "actor"` with `"catalog_ref": null`.
- Emit parent `add_container` operations BEFORE child `add_container` and `add_node` operations.

STEP 2 — EVERY NODE WITH OFFICIAL SERVICE NAME & SUBTITLE:
- Emit an `add_node` for EVERY visible AWS service, resource, and actor icon — never omit repeated icons (each S3 bucket, Lambda function, or DynamoDB table gets its own distinct snake_case `id`).
- Keep visible labels concise (§1.3): `node.label <= 28`, `container.label <= 32`, `subtitle <= 24`, `edge.label <= 42` chars; move rich callout/API/IAM/security constraint details into `edge.description` (<= 16 KiB/edge, <= 256 KiB/page).
- Numbered step badges (`1..18`, `1..13`, `1..6`) and tiny error loops (`Er`) belong in `edge.label` ONLY when visible in the diagram — NEVER create nodes for them or invent sequence numbering.
- Ignore titles, watermarks, and legend boxes (`Asynchronous trigger`, `A typical block`, etc.); preserve distinct `subtitle`s on repeated services.
- Put the official AWS service/resource name in `label` and the specific instance, bucket, table, or function suffix in `subtitle` (e.g. `"label": "Amazon S3 bucket", "subtitle": "WebUIBucket"`, `"label": "AWS Lambda", "subtitle": "Gremlin Resolver"`).
- Populate `catalog_ref` with `catalog_id: "aws-icons"` and matching `entry_id`/`slug` from `catalog_hints` (and `"catalog_ref": null` for non-AWS `external_system`/`actor` nodes).

STEP 3 — TRACE EVERY ARROW, BRANCHED BUS / T-JUNCTION, BORDER ARROW & DIRECTION:
- Trace EVERY connector line and arrowhead in the image from source to target; separate caller->callee API calls from IAM permissions when both are shown.
- CRITICAL — Branched orthogonal bus lines & T-junctions: a single stem leaving a service (such as AWS AppSync, AWS Fargate, Amazon CloudFront, or AWS Lambda) frequently splits at a T-junction or shared bus into 2–4 targets across different `component_group` boxes. Follow EVERY branch to its endpoint and emit one `add_edge` per branch!
- Direct border-crossing arrows: when a single line/arrow from an external actor (e.g., `Users` via `"Internet Connection"`) crosses a container border straight to an internal service (e.g., `Amazon EC2`), emit the direct edge `Users -> EC2` (`bidirectional` if `<-->`) rather than splitting it into two edges through the border container. Only connect to a container `id` when an arrow genuinely terminates on a container/group box border with no internal target node.
- Arrowhead direction (INSPECT BOTH ENDS OF EVERY LINE): whenever arrowheads appear at BOTH ends (`<-->`), such as `Users <-> EC2`, `EC2 <-> S3`, `EC2 <-> RDS`, `Lambda <-> DynamoDB/Neptune/OpenSearch`, `TwinMaker <-> S3/Grafana`, `Amplify <-> S3`, emit `"direction": "bidirectional"`, NEVER `"one_way"`. Emit `"direction": "one_way"` only for single-headed arrows (`-->`).

STEP 4 — MANDATORY PRE-OUTPUT COMPLETENESS & CONNECTIVITY AUDIT:
- NEVER return `"operations": []` in Pass 1 when reconstructing an image onto an empty page; on dense diagrams keep `summary` and `edge.label` concise (<= 42 chars) while keeping hard security constraints in bounded `edge.description` so complete JSON fits within output token limits.
- Before finalizing JSON, inspect EVERY `component_group` and EVERY node against the attached image.
- If ANY line crosses a container or `component_group` border in the image, that `add_edge` MUST be emitted — NEVER leave a visually connected `component_group` orphaned with zero cross-group edges!
- NEVER invent coordinates, widths, heights, waypoints, or XML — Rust computes deterministic layout automatically."#;

pub(crate) fn build_system_prompt_for_intent(
    visual_edge_audit: bool,
    is_empty_generate: bool,
    has_images: bool,
    intent: WorkloadIntent,
) -> String {
    let is_automation = intent == WorkloadIntent::EventDrivenAutomation;
    let mut system_prompt = if visual_edge_audit {
        let automation_audit_clause = if is_automation || intent == WorkloadIntent::General {
            " Secret/parameter stores strictly for secret/token-fetch edges and external VCS/repository nodes strictly for paired or `bidirectional` source-read + write/change edges;"
        } else {
            ""
        };
        format!(
            "You are prompt2aws Pass-2 Visual Edge Auditor ({SYSTEM_PROMPT_VERSION}).\n\
The containers and nodes in `WIRE CONTEXT` are ALREADY reconstructed with exact stable IDs.\n\
Focus 100% EXCLUSIVELY on verifying `topology.edges` against the attached architecture diagram image.\n\
Return ONLY a single valid JSON object conforming to `TopologyPatch` v1.\n\
HARD RULES:\n\
1. NEVER emit coordinates or layout fields (`x`, `y`, `w`, `h`, `width`, `height`, `waypoints`, `source_port`, `target_port`, `layout_overrides`, `raw_xml`, `<mxCell>`).\n\
2. Copy `target_page_id` and `base_topology_fingerprint` verbatim from the wire context.\n\
3. Fix EVERY finding in `validation_errors` (`AI_VISION_DISCONNECTED_GROUP`, `AI_VISION_ISOLATED_NODE`, `AI_VISION_EDGE_SANITY`, `AI_VISION_EDGE_AUDIT`).\n\
4. Trace EVERY T-junction / branched grey line in the attached image from its TRUE source node to EVERY arrowhead tip:\n\
   - Verify whether branched arrows originate from an API/orchestrator/compute node (e.g. `AppSync`, `API Gateway`, `S3`, `Fargate`, `Lambda`) rather than a database (`DynamoDB`, `RDS`, `Neptune`) or governance/config service (`AWS Config`, `CloudWatch`, `CloudTrail`).\n\
   - Check EVERY isolated node (e.g. `Amazon ECR` / `Container image`, buckets, resolvers) for missed incoming or outgoing arrows.\n\
   - Verify arrowhead directions: `\"direction\": \"bidirectional\"` for `<-->` double-headed arrows and `\"direction\": \"one_way\"` for single-headed arrows.\n\
5. Keep `edge.label` concise (<= 42 chars), preserve short safety guardrails (`No auto-merge`, `Manual review`) in `subtitle`/`edge.label`, and put rich API/protocol/IAM/security constraint details into `edge.description` (<= 16 KiB/edge, <= 256 KiB/page; `update_edge` `changes.description` accepts string or `null` to clear). Separate API calls from IAM permissions; preserve visible sequence numbers only.\n\
6. AWS & flow rules: keep External/Actor nodes outside `aws_cloud` (triggers root-left, repos/reviewers in `external_zone` outside `aws_cloud`, never mixed); Global services (`IAM`, `Route 53`, `CloudFront`, `WAF`) in `aws_account` outside `region`;{automation_audit_clause} parallel observability (`Lambda -> CloudWatch Logs` & `CloudWatch Alarm`; `Logs -> Alarm` ONLY w/ Metric Filter); connect `IAM Roles` ONLY to compute workloads (plural/split for >= 2 workloads; NEVER draw IAM->target service edges—put IAM actions in runtime `edge.description`).\n\
7. Return ONLY a surgical `TopologyPatch` operating on edges (`delete_edge` for wrong edges, `add_edge` for missing/corrected edges, `update_edge` for direction/label/description fixes).\n\
   - Do NOT delete existing containers or nodes.\n\
   - Use ONLY existing node/container IDs from `WIRE CONTEXT` for `from` and `to`.\n\
   - If ALL edges in `WIRE CONTEXT` already match the attached image accurately, return `\"operations\": []`.\n\
SURGICAL EDGE AUDIT EXAMPLE OUTPUT:\n\
{FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE}"
        )
    } else if is_empty_generate {
        let automation_empty_clause = if is_automation {
            " Secret stores: secret/token fetch only; external repos: paired/`bidirectional` source-read + write/change. `Orchestrator`/`Agent`: preserve BOTH telemetry-read + audit-write edges and repo-read + write/change edges."
        } else {
            ""
        };
        format!(
            "prompt2aws AWS Architect ({SYSTEM_PROMPT_VERSION}) - Empty page: `TopologyPatch` v1 (compact single-line JSON, no blank lines).\n\
RULES:\n\
1. No coords/XML (`x,y,w,h,width,height,waypoints,source_port,target_port,layout_overrides,raw_xml,<mxCell>`).\n\
2. Non-empty operations (NEVER `operations: []`); unique IDs (containers->nodes->edges); copy `target_page_id`, `base_topology_fingerprint`.\n\
3. §1.3: `node.label <= 28`, `container.label <= 32`, `subtitle <= 24`, `edge.label <= 42`; guardrails (`No auto-merge`, `Manual review`) in `subtitle`/`edge.label`; details in `edge.description` (<= 16 KiB/edge, <= 256 KiB/page).\n\
4. ADR-014: Regional serverless (Lambda,APIGW,S3,DDB,SQS/SNS,EB,StepFn,CW,SSM,Bedrock,KMS,Secrets) in `region` (no subnets); Global (`IAM`,`R53`,`CF`,`WAF`) in `aws_account` outside `region`. NEVER invent `VPC`, `NAT`, `actors`, or `timeline`.\n\
5. External/Actor outside `aws_cloud` (callers root-left, external sinks in `external_zone`, never in one external box).{automation_empty_clause}\n\
6. Parallel `Lambda -> CW Logs` & `Alarm` (`Logs -> Alarm` ONLY w/ Metric Filter). Connect `IAM Roles` ONLY to compute (plural/split for >=2 workloads; NEVER IAM->service edges; separate API calls from IAM permissions in `edge.description`); `catalog_ref` (`aws-icons`) via `catalog_hints` (`null` for `actor`/`external_system`); seq only if sourced.\n\
EXAMPLE:\n\
{FEW_SHOT_GENERATE_MULTI_TIER_EXAMPLE}"
        )
    } else {
        let automation_patch_rule = if is_automation {
            "\n6. Secret & Bidirectional Edge Completeness: Secret/parameter stores strictly carry secret/token-fetch edges (encrypted/decrypted read), never repo-read or PR/write labels; external repositories strictly carry paired or `bidirectional` source-read + write/change edges. Any `Orchestrator`/`Collector`/`Agent` MUST preserve BOTH telemetry/log-read + audit-write edges and repo-read + write/change edges.\n7. Prefer `catalog_hints`; keep patches minimal and surgical."
        } else {
            "\n6. Prefer `catalog_hints`; keep patches minimal and surgical."
        };
        format!(
            "You are prompt2aws semantic architecture assistant ({SYSTEM_PROMPT_VERSION}).\n\
Return ONLY a valid JSON `TopologyPatch` v1 (compact single-line JSON, no blank lines).\n\
HARD RULES:\n\
1. NEVER emit layout/XML (`x`, `y`, `w`, `h`, `width`, `height`, `waypoints`, `source_port`, `target_port`, `layout_overrides`, `raw_xml`, `<mxCell>`).\n\
2. Unique snake_case IDs; never reuse existing IDs. Copy `target_page_id` and `base_topology_fingerprint` verbatim.\n\
3. Labels & descriptions (§1.3): `node.label <= 28`, `container.label <= 32`, `subtitle <= 24`, `edge.label <= 42` chars; keep short safety guardrails (`No auto-merge`, `Manual review`) in `subtitle`/`edge.label`; put rich API/protocol/IAM/security details in `edge.description` (`add_edge` optional, `update_edge` `changes.description` string or `null` to clear; <= 16 KiB/edge, <= 256 KiB/page).\n\
4. Scopes & ADR-014: Regional serverless in `region` (outside subnets); Global (`IAM`, `Route 53`, `CloudFront`, `WAF`) in `aws_account` (or `aws_cloud`) outside `region`; VPC resources in valid containers. External/Actor nodes strictly outside `aws_cloud` (triggers root-left, external sinks in `external_zone` outside `aws_cloud`—never mix both in one external box). NEVER invent VPC, NAT, actors, or timelines; sequence numbers ONLY when sourced.\n\
5. Observability & IAM: Parallel fan-out `Lambda -> CloudWatch Logs` and `Lambda -> CloudWatch Alarm` (native metrics); connect `Logs -> Alarm` ONLY with explicit Metric Filter evidence. Connect `IAM Roles` ONLY to compute workloads (plural label or split per-workload least-privilege roles when covering >= 2 workloads; NEVER draw edges from IAM directly to downstream services like Bedrock/SSM/CW Logs/S3/DDB—separate API calls from IAM permissions by recording IAM actions in runtime `edge.description`).{automation_patch_rule}\n\
EXAMPLE:\n\
{FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE}"
        )
    };

    if has_images && !visual_edge_audit {
        system_prompt.push_str(VISION_RECONSTRUCTION_PROTOCOL);
    }
    system_prompt
}

pub(crate) fn build_selection_focus_note(selection: &AiSelection) -> String {
    if selection.node_ids.is_empty()
        && selection.container_ids.is_empty()
        && selection.edge_ids.is_empty()
    {
        return String::new();
    }
    let mut parts = Vec::new();
    if !selection.container_ids.is_empty() {
        parts.push(format!(
            "selected_containers=[{}]",
            selection.container_ids.join(", ")
        ));
    }
    if !selection.node_ids.is_empty() {
        parts.push(format!(
            "selected_nodes=[{}]",
            selection.node_ids.join(", ")
        ));
    }
    if !selection.edge_ids.is_empty() {
        parts.push(format!(
            "selected_edges=[{}]",
            selection.edge_ids.join(", ")
        ));
    }
    format!(
        "\n\nACTIVE SELECTION FOCUS: {} — prioritize targeting these elements/containers unless the request explicitly asks to modify other areas.",
        parts.join("; ")
    )
}

pub(crate) fn build_vision_note(visual_edge_audit: bool, image_count: usize) -> String {
    if image_count == 0 {
        return String::new();
    }
    if visual_edge_audit {
        format!(
            "\n\nPASS-2 VISUAL EDGE AUDIT ({image_count} image attachment(s)): Inspect `topology.edges` and `validation_errors` in the wire context against the attached image. Emit ONLY surgical `delete_edge` / `add_edge` / `update_edge` fixes (keeping `edge.label <= 42` chars and rich API/IAM/security details in bounded `edge.description`, or `operations: []` if all edges are already accurate)."
        )
    } else {
        format!(
            "\n\nATTACHED DIAGRAM IMAGE(S): {image_count} image attachment(s) provided. Reconstruct the architecture visible in the image(s) faithfully without inventing VPC/NAT/actors/timeline."
        )
    }
}

pub(crate) fn build_heal_note(
    visual_edge_audit: bool,
    heal_round: u8,
    has_images: bool,
    is_quality_refinement: bool,
    prev_truncated: bool,
) -> String {
    if visual_edge_audit || heal_round <= 1 {
        return String::new();
    }
    let mut note = if has_images {
        format!(
            "\n\nSELF-HEALING ROUND {heal_round}: Fix ALL structured `validation_errors` listed in the wire context — including any `AI_VISION_DISCONNECTED_GROUP` findings by carefully re-examining the attached image for missed cross-group arrows, branched T-junctions, or container-border connectors while preserving hard security constraints in bounded `edge.description` — and return a valid replacement `TopologyPatch` JSON."
        )
    } else if is_quality_refinement {
        format!(
            "\n\nSEMANTIC QUALITY REFINEMENT (ROUND {heal_round}): The topology passed schema/scope checks but triggered high-signal architectural quality warning(s) in `validation_errors`. Apply surgical fixes ONLY for the flagged warnings onto the current topology in `WIRE CONTEXT` using source evidence (move External/Actor nodes outside `aws_cloud`, lift Global services like `IAM` into `aws_account` outside `region`, restrict secret/parameter stores to secret/token-fetch edges and external repositories to paired/`bidirectional` source-read + write/change edges, add missing telemetry/evidence-read or `bidirectional` flow on log stores, split mixed trigger vs sink external boxes, rename singular IAM role labels covering >= 2 compute workloads to plural (`IAM Roles`) or split per-workload roles, delete any edges flagged by `VALIDATOR_BP_IAM_DIRECT_TO_TARGET_SERVICE` from IAM to downstream services while recording those IAM action names in runtime `edge.description`, or keep parallel observability unless Metric Filter is evidenced). NEVER drop valid nodes or unflagged edges or invent unrequested services, VPC/NAT, actors, or timelines; preserve hard security constraints in bounded `edge.description`, and return a surgical `TopologyPatch` JSON operating on the current topology."
        )
    } else {
        format!(
            "\n\nSELF-HEALING ROUND {heal_round}: Fix ALL structured `validation_errors` listed in the wire context (preserving hard security constraints in bounded `edge.description` and never inventing VPC/NAT/actors/timeline) and return a valid replacement `TopologyPatch` JSON."
        )
    };
    if heal_round > 1 && prev_truncated {
        note.push_str(TRUNCATION_RECOVERY_NOTE);
    }
    note
}

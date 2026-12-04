//! Structured prompt builder using `p2a_schema::build_ai_wire_request` + `Redactor`.

use std::collections::BTreeSet;

use p2a_ports::{AiCompletionRequest, AiImageAttachment};
use p2a_schema::{
    build_ai_wire_request, AiSelection, ArchitectureDocument, CatalogHint, ValidationIssue,
};
use p2a_security::{sanitize_untrusted_context, RedactionReport, Redactor};

use crate::error::{ai_error_codes, AiError};

pub const SYSTEM_PROMPT_VERSION: &str = "p2a-ai-prompt/3";

const MAX_CONTEXT_JSON_BYTES: usize = 256 * 1024;

/// Pages exceeding this node count automatically summarize non-selected topology regions
/// so large architectures remain within `max_context_bytes` (`T2.2`).
pub const LARGE_TOPOLOGY_NODE_THRESHOLD: usize = 100;

/// Compact, schema-valid 1-shot `TopologyPatch` v1 example for surgical patches on existing pages.
pub const FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE: &str = r#"{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"sha256:COPY_FROM_CONTEXT","summary":"Add S3 static bucket connected from CloudFront","source":{"actor":"ai","request_id":"req-1"},"operations":[{"op":"add_node","node":{"id":"static_assets_s3","kind":"service","label":"Static Assets Bucket","catalog_ref":{"catalog_id":"aws-official","entry_id":"service:storage:amazon-simple-storage-service","kind":"service","slug":"amazon-simple-storage-service"}}},{"op":"add_edge","edge":{"id":"edge_cf_to_s3","from":"cloudfront","to":"static_assets_s3","label":"Origin HTTPS","direction":"one_way"}}]}"#;

/// Schema-valid multi-tier AWS `TopologyPatch` v1 few-shot example for generating onto empty pages.
/// Demonstrates proper nesting (`aws_cloud -> vpc -> public_subnet / private_subnet -> component_group`),
/// valid AWS scopes, canonical `aws-icons` catalog references, and directional edges.
pub const FEW_SHOT_GENERATE_MULTI_TIER_EXAMPLE: &str = r#"{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"sha256:COPY_FROM_CONTEXT","summary":"Generate multi-tier HA AWS web architecture","source":{"actor":"ai","request_id":"gen-1"},"operations":[{"op":"add_container","container":{"id":"aws_cloud","kind":"aws_cloud","label":"AWS Cloud"}},{"op":"add_container","container":{"id":"vpc_prod","kind":"vpc","label":"Production VPC","subtitle":"10.0.0.0/16","parent":"aws_cloud"}},{"op":"add_container","container":{"id":"public_subnet","kind":"public_subnet","label":"Public Subnet","subtitle":"10.0.1.0/24","parent":"vpc_prod"}},{"op":"add_container","container":{"id":"private_subnet","kind":"private_subnet","label":"Private Subnet","subtitle":"10.0.10.0/24","parent":"vpc_prod"}},{"op":"add_container","container":{"id":"web_ui_group","kind":"component_group","label":"Web & API Tier","parent":"private_subnet"}},{"op":"add_container","container":{"id":"data_tier_group","kind":"component_group","label":"Data Tier","parent":"private_subnet"}},{"op":"add_node","node":{"id":"cloudfront","kind":"service","label":"Amazon CloudFront","parent":"aws_cloud","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:networking-content-delivery:amazon-cloudfront","kind":"service","category":"networking-content-delivery","slug":"amazon-cloudfront","asset":"icons/services/networking-content-delivery/amazon-cloudfront.svg"}}},{"op":"add_node","node":{"id":"s3_assets","kind":"service","label":"Amazon S3","subtitle":"Static Assets","parent":"aws_cloud","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:storage:amazon-simple-storage-service","kind":"service","category":"storage","slug":"amazon-simple-storage-service","asset":"icons/services/storage/amazon-simple-storage-service.svg"}}},{"op":"add_node","node":{"id":"alb","kind":"service","label":"Application Load Balancer","parent":"public_subnet","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:networking-content-delivery:elastic-load-balancing","kind":"service","category":"networking-content-delivery","slug":"elastic-load-balancing","asset":"icons/services/networking-content-delivery/elastic-load-balancing.svg"}}},{"op":"add_node","node":{"id":"ecs_app","kind":"service","label":"Amazon ECS","subtitle":"Fargate Web App","parent":"web_ui_group","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:containers:amazon-elastic-container-service","kind":"service","category":"containers","slug":"amazon-elastic-container-service","asset":"icons/services/containers/amazon-elastic-container-service.svg"}}},{"op":"add_node","node":{"id":"rds_primary","kind":"service","label":"Amazon RDS","subtitle":"Multi-AZ PostgreSQL","parent":"data_tier_group","catalog_ref":{"catalog_id":"aws-icons","entry_id":"service:databases:amazon-rds","kind":"service","category":"databases","slug":"amazon-rds","asset":"icons/services/databases/amazon-rds.svg"}}},{"op":"add_edge","edge":{"id":"edge_cf_s3","from":"cloudfront","to":"s3_assets","label":"Static Origin","direction":"one_way"}},{"op":"add_edge","edge":{"id":"edge_cf_alb","from":"cloudfront","to":"alb","label":"HTTPS","direction":"one_way"}},{"op":"add_edge","edge":{"id":"edge_alb_ecs","from":"alb","to":"ecs_app","label":"HTTP 8080","direction":"one_way"}},{"op":"add_edge","edge":{"id":"edge_ecs_rds","from":"ecs_app","to":"rds_primary","label":"PostgreSQL 5432","direction":"one_way"}}]}"#;

/// Compact, schema-valid 1-shot `TopologyPatch` v1 example for Pass-2 surgical Visual Edge Audits.
pub const FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE: &str = r#"{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"sha256:COPY_FROM_CONTEXT","summary":"Fix misattributed database fan-out edge and add missing ECR pull arrow","source":{"actor":"ai","request_id":"audit-1"},"operations":[{"op":"delete_edge","id":"edge_wrong_db_to_lambda"},{"op":"add_edge","edge":{"id":"edge_appsync_to_lambda","from":"appsync","to":"gremlin_lambda","label":"Invoke","direction":"one_way"}},{"op":"add_edge","edge":{"id":"edge_fargate_to_ecr","from":"fargate","to":"ecr_image","label":"Pull image","direction":"one_way"}}]}"#;

#[derive(Debug, Clone)]
pub struct PromptBuildInput<'a> {
    pub request_id: &'a str,
    pub model: Option<String>,
    pub user_prompt: &'a str,
    pub document: &'a ArchitectureDocument,
    pub page_id: &'a str,
    pub selection: AiSelection,
    pub catalog_hints: Vec<CatalogHint>,
    pub validation_errors: Vec<ValidationIssue>,
    pub heal_round: u8,
    pub max_output_tokens: u32,
    pub max_context_bytes: usize,
    pub image_attachments: Vec<AiImageAttachment>,
    pub visual_edge_audit: bool,
}

/// Builds a redacted, coordinate-free `AiCompletionRequest` strictly via `AiWireRequest`.
pub fn build_completion_request(
    input: PromptBuildInput<'_>,
) -> Result<(AiCompletionRequest, RedactionReport), AiError> {
    if input.user_prompt.trim().is_empty() {
        return Err(AiError::InvalidInput {
            code: ai_error_codes::EMPTY_PROMPT,
            message: "user prompt must not be empty".to_string(),
        });
    }

    let mut validated_images = Vec::with_capacity(input.image_attachments.len());
    for img in &input.image_attachments {
        let normalized = img.normalized().map_err(|reason| AiError::InvalidInput {
            code: ai_error_codes::INVALID_IMAGE,
            message: reason,
        })?;
        validated_images.push(normalized);
    }

    let redactor = Redactor::new();
    let (clean_prompt, mut redaction) = redactor.redact_text(input.user_prompt.trim());

    let wire = build_ai_wire_request(
        input.document,
        input.page_id,
        input.request_id,
        input.selection.clone(),
        input.catalog_hints,
        input.validation_errors.clone(),
    )
    .map_err(|err| AiError::InvalidInput {
        code: ai_error_codes::PAGE_NOT_FOUND,
        message: err.to_string(),
    })?;

    let is_empty_generate = wire.topology.containers.is_empty() && wire.topology.nodes.is_empty();

    let mut wire_val = serde_json::to_value(&wire).map_err(|err| AiError::InvalidInput {
        code: ai_error_codes::SCHEMA_ERROR,
        message: err.to_string(),
    })?;
    summarize_large_topology_context(&mut wire_val, &input.selection);
    let wire_redaction = redactor.redact_json_value(&mut wire_val);
    sanitize_wire_strings(&mut wire_val);
    redaction.redacted_count += wire_redaction.redacted_count;
    for cat in wire_redaction.categories {
        if !redaction.categories.contains(&cat) {
            redaction.categories.push(cat);
        }
    }

    let wire_json = serde_json::to_string(&wire_val).map_err(|err| AiError::InvalidInput {
        code: ai_error_codes::SCHEMA_ERROR,
        message: err.to_string(),
    })?;
    let context_budget = if input.max_context_bytes == 0 {
        MAX_CONTEXT_JSON_BYTES
    } else {
        input.max_context_bytes.min(MAX_CONTEXT_JSON_BYTES)
    };
    if wire_json.len() > context_budget {
        return Err(AiError::InvalidInput {
            code: ai_error_codes::BUDGET_EXCEEDED,
            message: format!(
                "AI wire context exceeds maximum budget ({} > {} bytes)",
                wire_json.len(),
                context_budget
            ),
        });
    }

    let mut system_prompt = if input.visual_edge_audit {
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
5. Return ONLY a surgical `TopologyPatch` operating on edges (`delete_edge` for wrong edges, `add_edge` for missing/corrected edges, `update_edge` for direction/label fixes).\n\
   - Do NOT delete existing containers or nodes.\n\
   - Use ONLY existing node/container IDs from `WIRE CONTEXT` for `from` and `to`.\n\
   - If ALL edges in `WIRE CONTEXT` already match the attached image accurately, return `\"operations\": []`.\n\
SURGICAL EDGE AUDIT EXAMPLE OUTPUT:\n\
{FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE}"
        )
    } else if is_empty_generate {
        format!(
            "You are prompt2aws AWS Solutions Architect assistant ({SYSTEM_PROMPT_VERSION}).\n\
The target page is currently empty. Generate a complete, well-structured, multi-tier AWS architecture.\n\
Return ONLY a single valid JSON object conforming to `TopologyPatch` v1.\n\
HARD RULES:\n\
1. NEVER emit coordinates or layout fields (`x`, `y`, `w`, `h`, `width`, `height`, `waypoints`, `source_port`, `target_port`, `layout_overrides`, `raw_xml`, `<mxCell>`).\n\
2. Use stable snake_case IDs (`[a-z][a-z0-9_-]{{0,63}}`). Emit `add_container` BEFORE any child `add_container` or `add_node`, and emit all nodes BEFORE `add_edge`.\n\
3. Copy `target_page_id` and `base_topology_fingerprint` verbatim from the wire context.\n\
4. Build proper nested AWS multi-tier hierarchy when VPC/network tiers apply: `aws_cloud` -> `vpc` -> `public_subnet` / `private_subnet` -> `component_group` (e.g. Web UI component, App/API component, Data component).\n\
5. Strictly respect AWS scopes:\n\
   - Global & Regional non-VPC services (CloudFront, Route 53, WAF, S3, DynamoDB, API Gateway, SQS, SNS, EventBridge, Cognito) MUST be placed in `aws_cloud` (or `region`) — NEVER inside `public_subnet` or `private_subnet`.\n\
   - VPC/Subnet services (ALB/ELB in `public_subnet`; ECS/EKS/EC2/RDS/Aurora/ElastiCache in `private_subnet` or nested `component_group`).\n\
6. Use canonical `catalog_ref` with `catalog_id: \"aws-icons\"` and matching `entry_id`/`slug` from `catalog_hints`.\n\
7. Connect services with clean, directional `add_edge` operations with concise protocol/action labels.\n\
MULTI-TIER GENERATE EXAMPLE OUTPUT:\n\
{FEW_SHOT_GENERATE_MULTI_TIER_EXAMPLE}"
        )
    } else {
        format!(
            "You are prompt2aws semantic architecture assistant ({SYSTEM_PROMPT_VERSION}).\n\
Return ONLY a single valid JSON object conforming to `TopologyPatch` v1.\n\
HARD RULES:\n\
1. NEVER emit coordinates or layout fields (`x`, `y`, `w`, `h`, `width`, `height`, `waypoints`, `source_port`, `target_port`, `layout_overrides`, `raw_xml`, `<mxCell>`).\n\
2. Use stable snake_case IDs (`[a-z][a-z0-9_-]{{0,63}}`). Never reuse existing IDs for new elements.\n\
3. Copy `target_page_id` and `base_topology_fingerprint` verbatim from the wire context.\n\
4. Respect AWS scopes: Global/Regional services belong outside VPC/Subnet unless connected via VPC Endpoint; VPC/Subnet resources belong inside valid parent containers.\n\
5. Prefer `catalog_ref` entries from `catalog_hints` when available.\n\
6. Keep patches minimal and surgical.\n\
COMPACT EXAMPLE OUTPUT:\n\
{FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE}"
        )
    };

    if !validated_images.is_empty() && !input.visual_edge_audit {
        system_prompt.push_str(
            "\n\nVISION / DIAGRAM RECONSTRUCTION — 4-STEP PROTOCOL:\n\
An architecture diagram image is attached. Faithfully reconstruct the ENTIRE visible architecture into a single valid `TopologyPatch` v1 JSON by following all 4 steps in order:\n\
\n\
STEP 1 — EXACT CONTAINER HIERARCHY & EXTERNAL ACTORS:\n\
- Reconstruct every visible boundary box (`aws_cloud`, `aws_account`, `region`, `vpc`, `availability_zone`, `public_subnet`, `private_subnet`, `security_group`, `auto_scaling_group`) and every dashed/grouped sub-box as `component_group`.\n\
- Place external actors visible outside `AWS Cloud` (e.g. `Users`, clients, external systems) at root scope with `\"parent\": null` and `\"kind\": \"actor\"`.\n\
- Emit parent `add_container` operations BEFORE child `add_container` and `add_node` operations.\n\
\n\
STEP 2 — EVERY NODE WITH OFFICIAL SERVICE NAME & SUBTITLE:\n\
- Emit an `add_node` for EVERY visible AWS service, resource, and actor icon — never omit repeated icons (each S3 bucket, Lambda function, or DynamoDB table gets its own distinct snake_case `id`).\n\
- Put the official AWS service/resource name in `label` and the specific instance, bucket, table, or function suffix in `subtitle` (e.g. `\"label\": \"Amazon S3 bucket\", \"subtitle\": \"WebUIBucket\"`, `\"label\": \"AWS Lambda\", \"subtitle\": \"Gremlin Resolver\"`).\n\
- Populate `catalog_ref` with `catalog_id: \"aws-icons\"` and matching `entry_id`/`slug` from `catalog_hints`.\n\
\n\
STEP 3 — TRACE EVERY ARROW, BRANCHED BUS / T-JUNCTION, BORDER ARROW & DIRECTION:\n\
- Trace EVERY connector line and arrowhead in the image from source to target.\n\
- CRITICAL — Branched orthogonal bus lines & T-junctions: a single stem leaving a service (such as AWS AppSync, AWS Fargate, Amazon CloudFront, or AWS Lambda) frequently splits at a T-junction or shared bus into 2–4 targets across different `component_group` boxes. Follow EVERY branch to its endpoint and emit one `add_edge` per branch!\n\
- Container-border arrows: when an arrow terminates on or leaves the border of a container/group box, connect it cleanly to that container's `id` (or the clear target service inside it if the line enters the box).\n\
- Arrowhead direction: emit `\"direction\": \"bidirectional\"` for every `<-->` double-headed arrow and `\"direction\": \"one_way\"` for every single-headed arrow.\n\
\n\
STEP 4 — MANDATORY PRE-OUTPUT CONNECTIVITY AUDIT:\n\
- Before finalizing JSON, inspect EVERY `component_group` and EVERY node against the attached image.\n\
- If ANY line crosses a container or `component_group` border in the image, that `add_edge` MUST be emitted — NEVER leave a visually connected `component_group` orphaned with zero cross-group edges!\n\
- NEVER invent coordinates, widths, heights, waypoints, or XML — Rust computes deterministic layout automatically.",
        );
    }

    let selection_note = build_selection_focus_note(&input.selection);

    let vision_note = if !validated_images.is_empty() {
        if input.visual_edge_audit {
            format!(
                "\n\nPASS-2 VISUAL EDGE AUDIT ({} image attachment(s)): Inspect `topology.edges` and `validation_errors` in the wire context against the attached image. Emit ONLY surgical `delete_edge` / `add_edge` / `update_edge` fixes (or `operations: []` if all edges are already accurate).",
                validated_images.len()
            )
        } else {
            format!(
                "\n\nATTACHED DIAGRAM IMAGE(S): {} image attachment(s) provided. Reconstruct the architecture visible in the image(s) according to the user request.",
                validated_images.len()
            )
        }
    } else {
        String::new()
    };

    let heal_note = if input.visual_edge_audit {
        String::new()
    } else if input.heal_round > 1 {
        if !validated_images.is_empty() {
            format!(
                "\n\nSELF-HEALING ROUND {}: Fix ALL structured `validation_errors` listed in the wire context — including any `AI_VISION_DISCONNECTED_GROUP` findings by carefully re-examining the attached image for missed cross-group arrows, branched T-junctions, or container-border connectors — and return a valid replacement `TopologyPatch` JSON.",
                input.heal_round
            )
        } else {
            format!(
                "\n\nSELF-HEALING ROUND {}: Fix ALL structured `validation_errors` listed in the wire context and return a valid replacement `TopologyPatch` JSON.",
                input.heal_round
            )
        }
    } else {
        String::new()
    };

    let user_prompt = format!(
        "USER REQUEST:\n{clean_prompt}{selection_note}{vision_note}{heal_note}\n\nWIRE CONTEXT (JSON):\n{wire_json}"
    );

    Ok((
        AiCompletionRequest {
            request_id: input.request_id.to_string(),
            model: input.model,
            system_prompt,
            user_prompt,
            max_output_tokens: input.max_output_tokens,
            temperature_tenths: 1,
            expect_json: true,
            image_attachments: validated_images,
        },
        redaction,
    ))
}

fn build_selection_focus_note(selection: &AiSelection) -> String {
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

/// Filters large pages (> 100 nodes) around `selection` + 1-hop neighbors & ancestor containers
/// so outbound wire context stays bounded without modifying `base_topology_fingerprint`.
fn summarize_large_topology_context(wire_val: &mut serde_json::Value, selection: &AiSelection) {
    let Some(root_obj) = wire_val.as_object_mut() else {
        return;
    };
    let Some(topo_obj) = root_obj.get_mut("topology").and_then(|v| v.as_object_mut()) else {
        return;
    };
    let total_nodes = topo_obj
        .get("nodes")
        .and_then(|v| v.as_array())
        .map_or(0, Vec::len);
    if total_nodes <= LARGE_TOPOLOGY_NODE_THRESHOLD {
        return;
    }

    let mut focus_nodes: BTreeSet<String> = selection.node_ids.iter().cloned().collect();
    let mut focus_containers: BTreeSet<String> = selection.container_ids.iter().cloned().collect();

    // If user selected containers, include direct child nodes in focus.
    if let Some(nodes) = topo_obj.get("nodes").and_then(|v| v.as_array()) {
        for n in nodes {
            let parent = n.get("parent").and_then(|v| v.as_str());
            let id = n.get("id").and_then(|v| v.as_str());
            if let (Some(p), Some(nid)) = (parent, id) {
                if focus_containers.contains(p) {
                    focus_nodes.insert(nid.to_string());
                }
            }
        }
        // Fallback if selection is empty: keep first 60 deterministic nodes.
        if focus_nodes.is_empty() {
            for n in nodes.iter().take(60) {
                if let Some(nid) = n.get("id").and_then(|v| v.as_str()) {
                    focus_nodes.insert(nid.to_string());
                }
            }
        }
    }

    // Expand by 1-hop neighbors connected via edges.
    if let Some(edges) = topo_obj.get("edges").and_then(|v| v.as_array()) {
        let seed_nodes = focus_nodes.clone();
        for e in edges {
            let from = e.get("from").and_then(|v| v.as_str());
            let to = e.get("to").and_then(|v| v.as_str());
            if let (Some(f), Some(t)) = (from, to) {
                if seed_nodes.contains(f) || seed_nodes.contains(t) {
                    focus_nodes.insert(f.to_string());
                    focus_nodes.insert(t.to_string());
                }
            }
        }
    }

    // Retain focused nodes & collect their parent containers.
    let mut omitted_nodes = 0usize;
    if let Some(nodes) = topo_obj.get_mut("nodes").and_then(|v| v.as_array_mut()) {
        let before = nodes.len();
        nodes.retain(|n| {
            let keep = n
                .get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| focus_nodes.contains(id));
            if keep {
                if let Some(parent) = n.get("parent").and_then(|v| v.as_str()) {
                    focus_containers.insert(parent.to_string());
                }
            }
            keep
        });
        omitted_nodes = before.saturating_sub(nodes.len());
    }

    // Retain edges touching focused nodes.
    if let Some(edges) = topo_obj.get_mut("edges").and_then(|v| v.as_array_mut()) {
        edges.retain(|e| {
            let f = e.get("from").and_then(|v| v.as_str()).unwrap_or_default();
            let t = e.get("to").and_then(|v| v.as_str()).unwrap_or_default();
            focus_nodes.contains(f) && focus_nodes.contains(t)
        });
    }

    // Pull in ancestor containers of focused containers.
    if let Some(containers) = topo_obj.get("containers").and_then(|v| v.as_array()) {
        for _ in 0..8 {
            let mut added = false;
            for c in containers {
                if let Some(cid) = c.get("id").and_then(|v| v.as_str()) {
                    if focus_containers.contains(cid) {
                        if let Some(p) = c.get("parent").and_then(|v| v.as_str()) {
                            if focus_containers.insert(p.to_string()) {
                                added = true;
                            }
                        }
                    }
                }
            }
            if !added {
                break;
            }
        }
    }

    if let Some(containers) = topo_obj
        .get_mut("containers")
        .and_then(|v| v.as_array_mut())
    {
        containers.retain(|c| {
            c.get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| focus_containers.contains(id))
        });
    }

    root_obj.insert(
        "context_summarization".to_string(),
        serde_json::json!({
            "summarized": true,
            "original_node_count": total_nodes,
            "retained_node_count": focus_nodes.len(),
            "omitted_node_count": omitted_nodes
        }),
    );
}

/// Defangs prompt-injection directives inside untrusted node labels, notes, and metadata fields.
fn sanitize_wire_strings(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if matches!(
                    k.as_str(),
                    "label" | "subtitle" | "description" | "text" | "notes"
                ) {
                    if let Some(s) = v.as_str() {
                        *v = serde_json::Value::String(sanitize_untrusted_context(s, 512));
                        continue;
                    }
                }
                sanitize_wire_strings(v);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                sanitize_wire_strings(item);
            }
        }
        _ => {}
    }
}

//! Sprint 1 (T1.1) `/api/v1` endpoints: AI generate, YAML/JSON import, sample creation,
//! manual TopologyPatch, Terraform/Pricing/Simulation/Discovery workbench, RAM-only BYOK,
//! and bounded SSE event stream (`v1.0-to-100-percent-production-plan.md` §1 T1.1).

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_core::Stream;
use p2a_ai::{FnProgressSink, SemanticHealConfig, SemanticHealStatus};
use p2a_application::{
    estimate_architecture_cost_offline, AiArchitectureService, CloudDiscoveryService,
    GenerateTopologyRequest, LayoutService, RenderArchitectureRequest, WorkspaceDocumentService,
};
use p2a_iac::generate_terraform_bundle;
use p2a_infrastructure::build_cloud_discovery_by_target;
use p2a_infrastructure::wiring::probe_ai_provider_connection;
use p2a_layout::LayoutOptions;
use p2a_ports::{
    ApprovalActor, DiscoveryRequest, NeverCancelled, RuntimeRunRepository, SecretString,
};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, parse_json_with_report,
    parse_yaml_with_report, ArchitectureDocument,
};
use p2a_simulation::{simulate_architecture, SimulationConfig};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::dto::{
    AiGenerateRequestDto, ApiError, ApplyTopologyPatchRequestDto, CreateFromSampleRequestDto,
    DecideMcpProposalRequestDto, DiscoveryPreviewRequestDto, ImportYamlRequestDto,
    SaveSessionModelRequestDto, SessionByokRequestDto, SessionByokTestRequestDto,
    SessionModelTestRequestDto, SimulateRequestDto, API_CONTRACT_VERSION,
};
use crate::state::{CachedProposal, ServerState, MAX_CONCURRENT_SSE_STREAMS};

const SAMPLE_AWS_WORKLOAD: &str =
    include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SAMPLE_LOGICAL_ARCH: &str =
    include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");
const SAMPLE_SHORTHAND: &str =
    include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");

const SAMPLE_BLANK: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "my_aws_architecture"
  title: "My AWS Architecture"
  default_region: "us-east-1"
  tags: ["aws", "user-project"]
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes: []
      edges: []
"#;

const SAMPLE_HA_THREE_TIER: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "sample_ha_three_tier"
  title: "3-Tier HA Web App (ALB + ECS + RDS)"
  default_region: "us-east-1"
  tags: ["aws", "p2a-example", "sample:ha_three_tier"]
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
        - id: "vpc_prod"
          kind: "vpc"
          label: "Production VPC"
          subtitle: "10.0.0.0/16"
          parent: "aws_cloud"
        - id: "pub_subnet"
          kind: "public_subnet"
          label: "Public Subnet"
          subtitle: "10.0.1.0/24"
          parent: "vpc_prod"
        - id: "priv_app_subnet"
          kind: "private_subnet"
          label: "App Private Subnet"
          subtitle: "10.0.10.0/24"
          parent: "vpc_prod"
        - id: "priv_data_subnet"
          kind: "private_subnet"
          label: "Data Private Subnet"
          subtitle: "10.0.20.0/24"
          parent: "vpc_prod"
      nodes:
        - id: "users"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:general-icons:users", kind: "resource", category: "general-icons", slug: "users", asset: "icons/resources/general-icons/users.svg" }
          label: "Users"
          kind: "actor"
        - id: "cloudfront"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-cloudfront", kind: "service", category: "networking-content-delivery", slug: "amazon-cloudfront", asset: "icons/services/networking-content-delivery/amazon-cloudfront.svg" }
          label: "Amazon CloudFront"
          parent: "aws_cloud"
        - id: "waf"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:aws-waf", kind: "service", category: "security-identity", slug: "aws-waf", asset: "icons/services/security-identity/aws-waf.svg" }
          label: "AWS WAF"
          parent: "aws_cloud"
        - id: "alb"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:elastic-load-balancing", kind: "service", category: "networking-content-delivery", slug: "elastic-load-balancing", asset: "icons/services/networking-content-delivery/elastic-load-balancing.svg" }
          label: "Application Load Balancer"
          parent: "pub_subnet"
        - id: "ecs_app"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:containers:amazon-elastic-container-service", kind: "service", category: "containers", slug: "amazon-elastic-container-service", asset: "icons/services/containers/amazon-elastic-container-service.svg" }
          label: "Amazon ECS"
          subtitle: "Fargate Service"
          parent: "priv_app_subnet"
        - id: "rds_primary"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", category: "databases", slug: "amazon-rds", asset: "icons/services/databases/amazon-rds.svg" }
          label: "Amazon RDS"
          subtitle: "Multi-AZ PostgreSQL"
          parent: "priv_data_subnet"
        - id: "redis_cache"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-elasticache", kind: "service", category: "databases", slug: "amazon-elasticache", asset: "icons/services/databases/amazon-elasticache.svg" }
          label: "Amazon ElastiCache"
          subtitle: "Redis Cluster"
          parent: "priv_data_subnet"
        - id: "s3_assets"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3"
          subtitle: "Static Assets"
          parent: "aws_cloud"
      edges:
        - id: "e1"
          from: "users"
          to: "cloudfront"
          label: "HTTPS"
        - id: "e2"
          from: "cloudfront"
          to: "waf"
        - id: "e3"
          from: "waf"
          to: "alb"
        - id: "e4"
          from: "cloudfront"
          to: "s3_assets"
        - id: "e5"
          from: "alb"
          to: "ecs_app"
        - id: "e6"
          from: "ecs_app"
          to: "rds_primary"
        - id: "e7"
          from: "ecs_app"
          to: "redis_cache"
"#;

const SAMPLE_EVENT_DRIVEN: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "sample_event_driven_eda"
  title: "Event-Driven Microservices (EventBridge + SQS + Lambda)"
  default_region: "us-east-1"
  tags: ["aws", "p2a-example", "sample:event_driven_eda"]
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
        - id: "ingest_group"
          kind: "component_group"
          label: "Ingestion & Routing"
          parent: "aws_cloud"
        - id: "workers_group"
          kind: "component_group"
          label: "Async Workers & Storage"
          parent: "aws_cloud"
      nodes:
        - id: "users"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:general-icons:users", kind: "resource", category: "general-icons", slug: "users", asset: "icons/resources/general-icons/users.svg" }
          label: "Clients"
          kind: "actor"
        - id: "apigw"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-api-gateway", kind: "service", category: "networking-content-delivery", slug: "amazon-api-gateway", asset: "icons/services/networking-content-delivery/amazon-api-gateway.svg" }
          label: "Amazon API Gateway"
          parent: "ingest_group"
        - id: "eventbridge"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-eventbridge", kind: "service", category: "application-integration", slug: "amazon-eventbridge", asset: "icons/services/application-integration/amazon-eventbridge.svg" }
          label: "Amazon EventBridge"
          parent: "ingest_group"
        - id: "sqs_orders"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-simple-queue-service", kind: "service", category: "application-integration", slug: "amazon-simple-queue-service", asset: "icons/services/application-integration/amazon-simple-queue-service.svg" }
          label: "Amazon SQS"
          subtitle: "Orders Queue"
          parent: "workers_group"
        - id: "sns_notify"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-simple-notification-service", kind: "service", category: "application-integration", slug: "amazon-simple-notification-service", asset: "icons/services/application-integration/amazon-simple-notification-service.svg" }
          label: "Amazon SNS"
          subtitle: "Alerts Topic"
          parent: "workers_group"
        - id: "lambda_orders"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }
          label: "AWS Lambda"
          subtitle: "Order Processor"
          parent: "workers_group"
        - id: "ddb_orders"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-dynamodb", kind: "service", category: "databases", slug: "amazon-dynamodb", asset: "icons/services/databases/amazon-dynamodb.svg" }
          label: "Amazon DynamoDB"
          subtitle: "Orders Table"
          parent: "workers_group"
        - id: "s3_audit"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3"
          subtitle: "Event Archive"
          parent: "workers_group"
      edges:
        - id: "e1"
          from: "users"
          to: "apigw"
        - id: "e2"
          from: "apigw"
          to: "eventbridge"
        - id: "e3"
          from: "eventbridge"
          to: "sqs_orders"
        - id: "e4"
          from: "eventbridge"
          to: "sns_notify"
        - id: "e5"
          from: "eventbridge"
          to: "s3_audit"
        - id: "e6"
          from: "sqs_orders"
          to: "lambda_orders"
        - id: "e7"
          from: "lambda_orders"
          to: "ddb_orders"
"#;

fn resolve_sample_template(sample_id: &str) -> Option<(&'static str, &'static str, bool)> {
    match sample_id.trim().to_ascii_lowercase().as_str() {
        "blank" | "new" | "empty" => Some(("blank", SAMPLE_BLANK, false)),
        "aws_workload_discovery" | "golden1" | "aws" => {
            Some(("aws_workload_discovery", SAMPLE_AWS_WORKLOAD, true))
        }
        "logical_architecture" | "golden2" | "logical" => {
            Some(("logical_architecture", SAMPLE_LOGICAL_ARCH, true))
        }
        "shorthand_single_page" | "golden3" | "shorthand" => {
            Some(("shorthand_single_page", SAMPLE_SHORTHAND, true))
        }
        "ha_three_tier" | "three_tier" => Some(("ha_three_tier", SAMPLE_HA_THREE_TIER, true)),
        "event_driven_eda" | "eda" | "event_driven" => {
            Some(("event_driven_eda", SAMPLE_EVENT_DRIVEN, true))
        }
        _ => None,
    }
}

fn infer_sample_key_from_doc(doc: &ArchitectureDocument) -> Option<String> {
    for tag in &doc.meta.tags {
        if let Some(key) = tag.strip_prefix("sample:") {
            if resolve_sample_template(key).is_some() {
                return Some(key.to_string());
            }
        }
    }
    if doc.meta.id.starts_with("golden_aws_workload_discovery") {
        return Some("aws_workload_discovery".to_string());
    }
    if doc.meta.id.starts_with("golden_logical_architecture")
        || doc.meta.id.starts_with("golden_logical_order_platform")
    {
        return Some("logical_architecture".to_string());
    }
    if doc.meta.id.starts_with("golden_shorthand")
        || doc.meta.id.starts_with("shorthand_serverless_api")
    {
        return Some("shorthand_single_page".to_string());
    }
    if doc.meta.id.starts_with("sample_ha_three_tier") {
        return Some("ha_three_tier".to_string());
    }
    if doc.meta.id.starts_with("sample_event_driven_eda") {
        return Some("event_driven_eda".to_string());
    }
    None
}

fn ensure_example_tags(doc: &mut ArchitectureDocument, sample_key: &str) {
    if !doc.meta.tags.iter().any(|t| t == "p2a-example") {
        doc.meta.tags.push("p2a-example".to_string());
    }
    let sample_tag = format!("sample:{sample_key}");
    if !doc.meta.tags.iter().any(|t| t == &sample_tag) {
        doc.meta.tags.push(sample_tag);
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `POST /api/v1/documents/from-sample` — Creates or resets a local SQLite document from a built-in AWS template or Blank Canvas.
pub async fn create_from_sample_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<CreateFromSampleRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Some((sample_key, raw_yaml, is_example)) = resolve_sample_template(&req.sample_id) else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "UNKNOWN_SAMPLE",
            format!(
                "unknown sample_id '{}'; expected blank | aws_workload_discovery | ha_three_tier | event_driven_eda | logical_architecture | shorthand_single_page",
                req.sample_id
            ),
            false,
        ));
    };

    let wiring = Arc::clone(&state.wiring);
    let catalog = state.catalog();
    let now = unix_now_secs();
    let custom_id = req.document_id;
    let custom_title = req.title;
    let (doc, summary, version, rendered) = tokio::task::spawn_blocking(move || {
        let (mut doc, _) = parse_yaml_with_report(raw_yaml).map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                err.code(),
                err.to_string(),
                false,
            )
        })?;
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );

        let mut expected_rev: Option<u64> = None;
        if let Some(id) = custom_id.filter(|s| !s.trim().is_empty()) {
            doc.meta.id = id;
            if let Some(existing) = ws.open_document(&doc.meta.id).ok().flatten() {
                expected_rev = Some(existing.document_revision);
                doc.document_revision = existing.document_revision.saturating_add(1);
            } else {
                doc.document_revision = 0;
            }
        } else if is_example {
            // Examples reuse their canonical ID and cleanly reset from scratch instead of duplicating entries.
            if let Some(existing) = ws.open_document(&doc.meta.id).ok().flatten() {
                expected_rev = Some(existing.document_revision);
                doc.document_revision = existing.document_revision.saturating_add(1);
            } else {
                doc.document_revision = 0;
            }
        } else {
            // Blank user project always gets a fresh persistent ID.
            let base = doc.meta.id.clone();
            if ws.open_document(&doc.meta.id).ok().flatten().is_some() {
                let mut candidate = format!("{}_{}", base, now % 100_000);
                let mut suffix = 2u32;
                while ws.open_document(&candidate).ok().flatten().is_some() {
                    candidate = format!("{}_{}_{}", base, now % 100_000, suffix);
                    suffix = suffix.saturating_add(1);
                }
                doc.meta.id = candidate;
            }
            doc.document_revision = 0;
        }

        if let Some(title) = custom_title.filter(|s| !s.trim().is_empty()) {
            doc.meta.title = title;
        }
        if is_example {
            ensure_example_tags(&mut doc, sample_key);
        }

        let doc = canonicalize_document(&doc);
        let save_summary = if is_example {
            format!("Loaded/reset AWS example ({sample_key})")
        } else {
            "Created new blank AWS project".to_string()
        };
        let (summary, version) = ws
            .save_document(
                expected_rev,
                &doc,
                &ApprovalActor::WebUser,
                &save_summary,
                now,
            )
            .map_err(ApiError::from_app)?;
        let layout = LayoutService::new(&catalog)
            .render_architecture(&doc, &RenderArchitectureRequest::default())
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>((doc, summary, version, layout))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    let topo_fp = fingerprint_topology(&doc).unwrap_or_default();
    let full_fp = fingerprint_full(&doc).unwrap_or_default();
    state.emit_event(
        "document_created",
        serde_json::json!({ "document_id": summary.id, "revision": summary.document_revision }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": doc,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": summary,
        "version": version,
        "validation": rendered.validation,
        "layouts": rendered.layouts,
        "is_example": is_example
    })))
}

/// `POST /api/v1/documents/{id}/reset-sample` — Resets an example document cleanly back to its original pristine template.
pub async fn reset_sample_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let catalog = state.catalog();
    let now = unix_now_secs();
    let (doc, summary, version, rendered) = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(existing) = ws.open_document(&doc_id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                format!("document '{doc_id}' not found"),
                false,
            ));
        };
        let is_example_doc = existing.meta.tags.iter().any(|t| t == "p2a-example")
            || infer_sample_key_from_doc(&existing).is_some();
        if !is_example_doc {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "NOT_AN_EXAMPLE",
                "only built-in example documents can be auto-reset; user projects remain persistent",
                false,
            ));
        }
        let Some(sample_key) = infer_sample_key_from_doc(&existing) else {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "UNKNOWN_SAMPLE",
                "could not determine source example template for document",
                false,
            ));
        };
        let Some((_, raw_yaml, _)) = resolve_sample_template(&sample_key) else {
            return Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "UNKNOWN_SAMPLE",
                "example template missing",
                false,
            ));
        };
        let (mut fresh, _) = parse_yaml_with_report(raw_yaml).map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                err.code(),
                err.to_string(),
                false,
            )
        })?;
        fresh.meta.id = existing.meta.id.clone();
        ensure_example_tags(&mut fresh, &sample_key);
        fresh.document_revision = existing.document_revision.saturating_add(1);
        let fresh = canonicalize_document(&fresh);
        let (summary, version) = ws
            .save_document(
                Some(existing.document_revision),
                &fresh,
                &ApprovalActor::WebUser,
                &format!("Auto-reset AWS example ({sample_key}) on reload"),
                now,
            )
            .map_err(ApiError::from_app)?;
        let layout = LayoutService::new(&catalog)
            .render_architecture(&fresh, &RenderArchitectureRequest::default())
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>((fresh, summary, version, layout))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    let topo_fp = fingerprint_topology(&doc).unwrap_or_default();
    let full_fp = fingerprint_full(&doc).unwrap_or_default();
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": doc,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": summary,
        "version": version,
        "validation": rendered.validation,
        "layouts": rendered.layouts,
        "reset": true
    })))
}

/// `POST /api/v1/documents/{id}/save-copy` — Clones an example or project into a new persistent user project.
pub async fn save_copy_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let catalog = state.catalog();
    let now = unix_now_secs();
    let (doc, summary, version, rendered) = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(existing) = ws.open_document(&doc_id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                format!("document '{doc_id}' not found"),
                false,
            ));
        };
        let mut copy = existing.clone();
        let base_copy_id = format!(
            "my_{}_{}",
            doc_id.trim_start_matches("sample_"),
            now % 100_000
        );
        let mut candidate = base_copy_id.clone();
        let mut suffix = 2u32;
        while ws.open_document(&candidate).ok().flatten().is_some() {
            candidate = format!("{base_copy_id}_{suffix}");
            suffix = suffix.saturating_add(1);
        }
        copy.meta.id = candidate;
        copy.meta.title = format!("{} (My Copy)", existing.meta.title);
        copy.meta
            .tags
            .retain(|t| t != "p2a-example" && !t.starts_with("sample:"));
        if !copy.meta.tags.iter().any(|t| t == "user-project") {
            copy.meta.tags.push("user-project".to_string());
        }
        copy.document_revision = 0;
        let copy = canonicalize_document(&copy);
        let (summary, version) = ws
            .save_document(
                None,
                &copy,
                &ApprovalActor::WebUser,
                &format!("Saved persistent user copy from '{doc_id}'"),
                now,
            )
            .map_err(ApiError::from_app)?;
        let layout = LayoutService::new(&catalog)
            .render_architecture(&copy, &RenderArchitectureRequest::default())
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>((copy, summary, version, layout))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    let topo_fp = fingerprint_topology(&doc).unwrap_or_default();
    let full_fp = fingerprint_full(&doc).unwrap_or_default();
    state.emit_event(
        "document_created",
        serde_json::json!({ "document_id": summary.id, "revision": summary.document_revision }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": doc,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": summary,
        "version": version,
        "validation": rendered.validation,
        "layouts": rendered.layouts
    })))
}

/// `POST /api/v1/documents/import-yaml` — Parses, validates (with DocumentLimits), and optionally saves a `.p2a.yaml`/`.p2a.json` payload.
pub async fn import_yaml_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ImportYamlRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let res = tokio::task::spawn_blocking(move || {
        let is_json = req
            .format
            .as_deref()
            .is_some_and(|f| f.eq_ignore_ascii_case("json"));
        let (mut doc, migration) = if is_json {
            parse_json_with_report(&req.content)
        } else {
            parse_yaml_with_report(&req.content)
        }
        .map_err(|err| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                err.code(),
                err.to_string(),
                false,
            )
        })?;

        if let Some(id) = req.document_id_override.filter(|s| !s.trim().is_empty()) {
            doc.meta.id = id;
        }
        doc = canonicalize_document(&doc);

        let validator = ArchitectureValidator::new(&wiring.catalog);
        let validation = validator.validate(&doc, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "APP_VALIDATION_BLOCKED",
                format!(
                    "imported document failed validation with {} error(s)",
                    validation.errors().count()
                ),
                false,
            ));
        }

        let mut saved_summary = None;
        let mut saved_version = None;
        if req.save {
            let ws = WorkspaceDocumentService::new(
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                &wiring.policy,
            );
            if ws.open_document(&doc.meta.id).ok().flatten().is_some() {
                doc.meta.id = format!("{}_{}", doc.meta.id, now % 100_000);
            }
            doc.document_revision = 0;
            let (sum, ver) = ws
                .save_document(
                    None,
                    &doc,
                    &ApprovalActor::WebUser,
                    "Imported .p2a.yaml from web canvas",
                    now,
                )
                .map_err(ApiError::from_app)?;
            saved_summary = Some(sum);
            saved_version = Some(ver);
        }

        Ok::<_, ApiError>((doc, migration, validation, saved_summary, saved_version))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    let (doc, migration, validation, saved_summary, saved_version) = res;
    if let Some(ref sum) = saved_summary {
        state.emit_event(
            "document_imported",
            serde_json::json!({ "document_id": sum.id, "revision": sum.document_revision }),
        );
    }

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": doc,
        "migration": migration,
        "validation": validation,
        "summary": saved_summary,
        "version": saved_version,
        "saved": saved_summary.is_some()
    })))
}

/// `POST /api/v1/documents/{id}/topology-patch` — Applies a manual semantic `TopologyPatch` via `p2a-application` CAS + validator.
pub async fn apply_topology_patch_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ApplyTopologyPatchRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let (applied, layout) = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let res = ws.apply_topology_command(
            &id,
            req.expected_document_revision,
            &req.patch,
            &wiring.catalog,
            &ApprovalActor::CanvasUser,
            now,
        )?;
        let layout = LayoutService::new(&wiring.catalog)
            .render_architecture(&res.document, &RenderArchitectureRequest::default())?;
        Ok::<_, p2a_application::ApplicationError>((res, layout))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&applied.document).unwrap_or_default();
    let full_fp = fingerprint_full(&applied.document).unwrap_or_default();
    state.emit_event(
        "topology_updated",
        serde_json::json!({
            "document_id": applied.summary.id,
            "revision": applied.summary.document_revision,
            "topology_fingerprint": applied.summary.topology_fingerprint
        }),
    );

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": applied.document,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": applied.summary,
        "version": applied.version,
        "validation": applied.validation,
        "layouts": layout.layouts
    })))
}

/// `POST /api/v1/documents/generate` — Generates a brand-new architecture preview from natural language (never auto-commits).
pub async fn ai_generate_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<AiGenerateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let image_attachments = match req.image {
        Some(img_dto) => vec![img_dto.into_validated_port()?],
        None => Vec::new(),
    };

    let (provider, effective_model) = state.resolve_ai_provider_for_request(
        req.model_profile_id.as_deref(),
        req.provider.as_deref(),
        req.model,
    )?;

    let now = unix_now_secs();
    let doc_id = req
        .document_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("ai_arch_{}", now % 1_000_000));
    let doc_title = req
        .document_title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "AI Generated AWS Architecture".to_string());
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("web-gen-{now}"));

    let state_for_progress = Arc::clone(&state);
    let progress_sink = FnProgressSink(move |ev| {
        if let Ok(payload) = serde_json::to_value(ev) {
            state_for_progress.emit_event("ai_progress", payload);
        }
    });

    let ai_svc = AiArchitectureService::new(&state.wiring.catalog, &state.wiring.policy);
    let preview = ai_svc
        .generate_topology_with_progress(
            provider.as_ref(),
            &GenerateTopologyRequest {
                document_id: doc_id.clone(),
                document_title: doc_title,
                page_id: "page_main".to_string(),
                page_name: "Main Architecture".to_string(),
                user_prompt: req.prompt,
                request_id,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: req.max_heal_rounds.unwrap_or(3).clamp(1, 5),
                    model: effective_model,
                    image_attachments,
                    ..Default::default()
                },
                layout_options: LayoutOptions::default(),
            },
            &NeverCancelled,
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    let mut token = if preview.status == SemanticHealStatus::ReadyForApproval {
        AiArchitectureService::issue_approval_token(&preview, ApprovalActor::WebUser).ok()
    } else {
        None
    };
    if let Some(ref mut tok) = token {
        state.wiring.token_guard.sign(tok);
    }

    let topo_fp = preview
        .proposed_document
        .as_ref()
        .and_then(|d| fingerprint_topology(d).ok());

    let resp = serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposal_id": preview.provenance.proposal_id,
        "document_id": doc_id,
        "status": preview.status,
        "rounds_used": preview.rounds_used,
        "traces": preview.traces,
        "provenance": preview.provenance,
        "diff": preview.diff,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "proposed_topology_fingerprint": topo_fp,
        "preview_layout": preview.layout_preview,
        "layout_preview": preview.layout_preview,
        "requires_approval": preview.requires_approval,
        "committed": false
    });

    if let Ok(mut map) = state.proposals.write() {
        if map.len() >= 64 {
            if let Some(oldest) = map.keys().next().cloned() {
                map.remove(&oldest);
            }
        }
        map.insert(
            preview.provenance.proposal_id.clone(),
            CachedProposal { preview, token },
        );
    }

    Ok(Json(resp))
}

/// `GET /api/v1/documents/{id}/workbench/terraform` — Pure offline deterministic HCL baseline preview.
pub async fn workbench_terraform_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let bundle = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                "document not found",
                false,
            ));
        };
        generate_terraform_bundle(&doc, &wiring.catalog, None, ValidatorOptions::default()).map_err(
            |err| {
                ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "IAC_GENERATION_FAILED",
                    err.to_string(),
                    false,
                )
            },
        )
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "bundle": bundle
    })))
}

/// `GET /api/v1/documents/{id}/workbench/pricing` — Offline AWS cost estimate (never mutates doc).
pub async fn workbench_pricing_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let report = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                "document not found",
                false,
            ));
        };
        estimate_architecture_cost_offline(&doc, None)
            .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, "PRICING_ERROR", err, false))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "pricing": report
    })))
}

/// `POST /api/v1/documents/{id}/workbench/simulate` — Bounded deterministic local discrete-event simulation.
pub async fn workbench_simulate_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SimulateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let sim = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                "document not found",
                false,
            ));
        };
        let cfg = SimulationConfig {
            page_id: req.page_id,
            seed: req.seed.unwrap_or(42),
            initial_requests: req.initial_requests.unwrap_or(200).clamp(1, 50_000),
            max_events: req.max_events.unwrap_or(50_000).clamp(1, 500_000),
            ..Default::default()
        };
        simulate_architecture(&doc, &cfg, &NeverCancelled).map_err(|err| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "SIMULATION_ERROR",
                err.to_string(),
                false,
            )
        })
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "simulation": sim
    })))
}

/// `POST /api/v1/discovery/preview` — Read-only cloud/MiniStack/mock discovery preview (`requires_approval: true`).
pub async fn discovery_preview_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<DiscoveryPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let target = req.target.unwrap_or_else(|| "mock".to_string());
    let region = req.region.unwrap_or_else(|| "us-east-1".to_string());
    let doc_id = req
        .document_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("discovered_{}", region.replace('-', "_")));

    let adapter = build_cloud_discovery_by_target(&target, &region, None).map_err(|err| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            err.code,
            err.to_string(),
            err.is_retryable(),
        )
    })?;

    let existing_doc = if let Some(merge_id) = req.merge_into_document_id {
        let wiring = Arc::clone(&state.wiring);
        tokio::task::spawn_blocking(move || {
            let ws = WorkspaceDocumentService::new(
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                &wiring.policy,
            );
            ws.open_document(&merge_id)
        })
        .await
        .map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "SERVER_JOIN",
                err.to_string(),
                false,
            )
        })?
        .map_err(ApiError::from_app)?
    } else {
        None
    };

    let svc = CloudDiscoveryService::new(&state.wiring.catalog);
    let preview = svc
        .discover_preview(
            adapter.as_ref(),
            DiscoveryRequest {
                region,
                ..Default::default()
            },
            existing_doc.as_ref(),
            &doc_id,
            &NeverCancelled,
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "provenance": preview.provenance,
        "merge_summary": preview.merge_summary,
        "unknown_resource_ids": preview.unknown_resource_ids,
        "partial_failures": preview.partial_failures,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "layout_preview": preview.layout_preview,
        "requires_approval": preview.requires_approval
    })))
}

/// `GET /api/v1/session/byok` — Returns ONLY boolean provider readiness & optional non-secret base URL.
pub async fn get_byok_status_handler(
    State(state): State<Arc<ServerState>>,
) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "providers": state.byok_status(),
        "openai_compatible_base_url": state.openai_compatible_base_url()
    }))
}

/// `POST /api/v1/session/byok` — Stores or clears a volatile RAM-only BYOK key (and optional base URL)
/// for this server session.
pub async fn set_byok_session_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<SessionByokRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let provider_norm = req.provider.trim().to_ascii_lowercase();
    let clearing_key = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none();

    if provider_norm == "openai_compatible" {
        match req.base_url {
            Some(Some(ref raw_url)) => {
                state
                    .set_openai_compatible_base_url(Some(raw_url.as_str()))
                    .map_err(|msg| {
                        ApiError::new(StatusCode::BAD_REQUEST, "BYOK_INVALID_URL", msg, false)
                    })?;
            }
            Some(None) => {
                state.set_openai_compatible_base_url(None).map_err(|msg| {
                    ApiError::new(StatusCode::BAD_REQUEST, "BYOK_INVALID_URL", msg, false)
                })?;
            }
            None if clearing_key => {
                state.set_openai_compatible_base_url(None).map_err(|msg| {
                    ApiError::new(StatusCode::BAD_REQUEST, "BYOK_INVALID_URL", msg, false)
                })?;
            }
            None => {}
        }
    }
    state
        .set_session_secret(&req.provider, req.api_key.as_deref())
        .map_err(|msg| {
            ApiError::new(StatusCode::BAD_REQUEST, "BYOK_INVALID_PROVIDER", msg, false)
        })?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "providers": state.byok_status(),
        "openai_compatible_base_url": state.openai_compatible_base_url()
    })))
}

/// `POST /api/v1/session/byok/test` — Runs a bounded, redacted connectivity probe against the
/// selected AI provider (`mock | ollama | openai | gemini | bedrock | openai_compatible`).
pub async fn test_byok_session_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<SessionByokTestRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let probe = probe_ai_provider_connection(
        &req.provider,
        req.model,
        None,
        state.openai_compatible_base_url(),
        None,
        state.effective_secret_store(),
    )
    .await
    .map_err(|err| {
        let retryable = err.is_retryable();
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "BYOK_INVALID_PROVIDER",
            err.message,
            retryable,
        )
    })?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "provider": probe.provider,
        "ok": probe.ok,
        "status": probe.status,
        "message": probe.message,
        "latency_ms": probe.latency_ms
    })))
}

/// `GET /api/v1/session/models` — Lists RAM-only session custom AI model profiles (NEVER returns API keys).
pub async fn list_session_models_handler(
    State(state): State<Arc<ServerState>>,
) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "models": state.list_session_models()
    }))
}

/// `POST /api/v1/session/models` — Validates, normalizes, and upserts a RAM-only custom AI model profile.
pub async fn save_session_model_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<SaveSessionModelRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (model, models) = state
        .save_session_model(
            req.id.as_deref(),
            &req.provider_preset,
            &req.protocol,
            &req.model_id,
            req.api_key.as_deref(),
            req.base_url.as_deref(),
        )
        .map_err(|(status, code, msg)| ApiError::new(status, code, msg, false))?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "model": model,
        "models": models
    })))
}

/// `DELETE /api/v1/session/models/{id}` — Deletes a RAM-only custom model profile AND wipes its RAM secret.
pub async fn delete_session_model_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let models = state
        .delete_session_model(&id)
        .map_err(|(status, code, msg)| ApiError::new(status, code, msg, false))?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "deleted_id": id,
        "models": models
    })))
}

/// `POST /api/v1/session/models/test` — Runs a bounded, redacted connectivity test using either
/// inline unsaved credentials or a saved `profile_id`'s RAM secret without mutating stored profiles.
pub async fn test_session_model_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<SessionModelTestRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let inline_key = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SecretString::new);
    let inline_model = req
        .model_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let inline_base_url = req
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let (protocol, effective_model, effective_base_url, effective_secret) = if let Some(pid) = req
        .profile_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let Some(profile) = state.get_session_model(pid) else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "MODEL_NOT_FOUND",
                format!("session model profile '{pid}' not found"),
                false,
            ));
        };
        let proto = if req.protocol.trim().is_empty() {
            profile.protocol.clone()
        } else {
            req.protocol.trim().to_ascii_lowercase()
        };
        let model = inline_model.or_else(|| Some(profile.model_id.clone()));
        let base_url = inline_base_url.or_else(|| profile.base_url.clone());
        let secret = inline_key.or_else(|| state.get_session_model_secret(&profile.id));
        (proto, model, base_url, secret)
    } else {
        (
            req.protocol.trim().to_ascii_lowercase(),
            inline_model,
            inline_base_url,
            inline_key,
        )
    };

    let scoped_store = state.build_scoped_secret_store(&protocol, effective_secret, false);
    let (ollama_endpoint, custom_base_url) = if protocol == "ollama" {
        (effective_base_url, None)
    } else {
        (None, effective_base_url)
    };

    let probe = probe_ai_provider_connection(
        &protocol,
        effective_model,
        ollama_endpoint,
        custom_base_url,
        None,
        scoped_store,
    )
    .await
    .map_err(|err| {
        let retryable = err.is_retryable();
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "MODEL_INVALID_PROTOCOL",
            err.message,
            retryable,
        )
    })?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "provider": probe.provider,
        "ok": probe.ok,
        "status": probe.status,
        "message": probe.message,
        "latency_ms": probe.latency_ms
    })))
}

struct SseEventStream {
    rx: tokio::sync::mpsc::Receiver<Event>,
    state: Arc<ServerState>,
}

impl Stream for SseEventStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(ev)) => Poll::Ready(Some(Ok(ev))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for SseEventStream {
    fn drop(&mut self) {
        let mut cur = self.state.active_sse_streams.load(Ordering::SeqCst);
        while cur > 0 {
            match self.state.active_sse_streams.compare_exchange(
                cur,
                cur - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(next) => cur = next,
            }
        }
    }
}

/// `GET /api/v1/documents/{id}/mcp-proposals` — Lists pending proposals persisted by `prompt2aws-mcp` (`T3.2`).
pub async fn list_mcp_proposals_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let runs = tokio::task::spawn_blocking(move || {
        let _ = wiring.repo.purge_expired_runs(now);
        wiring.repo.list_runs(&id, Some("mcp_proposal"), 50)
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            err.code,
            err.message,
            false,
        )
    })?;

    let pending: Vec<serde_json::Value> = runs
        .into_iter()
        .filter(|r| r.status == "pending_approval")
        .map(|r| {
            serde_json::json!({
                "proposal_id": r.run_id,
                "document_id": r.document_id,
                "base_revision": r.document_revision,
                "fingerprint": r.fingerprint,
                "status": r.status,
                "created_at_epoch_secs": r.created_at_epoch_secs,
                "expires_at_epoch_secs": r.expires_at_epoch_secs,
                "diff": r.artifact.get("diff").cloned().unwrap_or(serde_json::Value::Null),
                "actor": r.artifact.get("approval_binding").and_then(|t| t.get("actor")).cloned().unwrap_or(serde_json::Value::Null)
            })
        })
        .collect();

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposals": pending
    })))
}

/// `POST /api/v1/documents/{id}/mcp-proposals/{pid}/decide` — Web Canvas approves or rejects an MCP proposal (`T3.2`).
pub async fn decide_mcp_proposal_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((doc_id, proposal_id)): AxumPath<(String, String)>,
    Json(req): Json<DecideMcpProposalRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let decision = req.decision.trim().to_ascii_lowercase();
    if decision != "approve" && decision != "reject" {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_DECISION",
            "decision must be 'approve' or 'reject'",
            false,
        ));
    }

    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let doc_id_clone = doc_id.clone();
    let pid_clone = proposal_id.clone();
    let decision_clone = decision.clone();

    let outcome = tokio::task::spawn_blocking(move || {
        let Some(mut run) = wiring.repo.get_run(&pid_clone).map_err(|e| {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.code, e.message, false)
        })?
        else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "PROPOSAL_NOT_FOUND",
                "MCP proposal not found",
                false,
            ));
        };
        if run.kind != "mcp_proposal" || run.document_id != doc_id_clone {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "PROPOSAL_NOT_FOUND",
                "MCP proposal does not match document",
                false,
            ));
        }
        if run.status != "pending_approval" {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "PROPOSAL_ALREADY_DECIDED",
                format!("proposal already decided (status='{}')", run.status),
                false,
            ));
        }
        if run.expires_at_epoch_secs.is_some_and(|exp| now > exp) {
            return Err(ApiError::new(
                StatusCode::GONE,
                "PROPOSAL_EXPIRED",
                "MCP proposal expired",
                false,
            ));
        }

        if decision_clone == "reject" {
            run.status = "rejected".to_string();
            let _ = wiring.repo.save_run(&run);
            return Ok(serde_json::json!({
                "api_version": API_CONTRACT_VERSION,
                "proposal_id": pid_clone,
                "status": "rejected",
                "committed": false
            }));
        }

        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(live_doc) = ws
            .open_document(&doc_id_clone)
            .map_err(ApiError::from_app)?
        else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                "document not found",
                false,
            ));
        };
        let live_fp = fingerprint_topology(&live_doc).unwrap_or_default();
        if let Some(exp_rev) = req.expected_document_revision {
            if live_doc.document_revision != exp_rev {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "EDIT_GATE_CONFLICT",
                    "document revision changed before approval",
                    false,
                ));
            }
        }
        if live_doc.document_revision != run.document_revision || live_fp != run.fingerprint {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "EDIT_GATE_CONFLICT",
                "document changed since MCP proposal was created",
                false,
            ));
        }

        let proposed_val = run.artifact.get("proposed_doc").cloned().ok_or_else(|| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CORRUPT_PROPOSAL",
                "missing proposed_doc in persisted MCP proposal",
                false,
            )
        })?;
        let mut next_doc: ArchitectureDocument =
            serde_json::from_value(proposed_val).map_err(|e| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "CORRUPT_PROPOSAL",
                    e.to_string(),
                    false,
                )
            })?;
        let summary_text = run
            .artifact
            .get("diff")
            .and_then(|d| d.get("patch_summary"))
            .and_then(|s| s.as_str())
            .unwrap_or("Approved MCP proposal from Web Canvas")
            .to_string();

        run.status = "committed".to_string();
        let _ = wiring.repo.save_run(&run);

        next_doc.document_revision = live_doc.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let (summary, version) = ws
            .save_document(
                Some(live_doc.document_revision),
                &next_doc,
                &ApprovalActor::WebUser,
                &summary_text,
                now,
            )
            .map_err(ApiError::from_app)?;

        Ok(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "proposal_id": pid_clone,
            "status": "committed",
            "committed": true,
            "document": next_doc,
            "summary": summary,
            "version": version
        }))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    state.emit_event(
        "mcp_proposal_decided",
        serde_json::json!({
            "document_id": doc_id,
            "proposal_id": proposal_id,
            "decision": decision
        }),
    );
    Ok(Json(outcome))
}

/// `GET /api/v1/events` — Bounded SSE stream (`schema_version = 1`, max 16 concurrent streams).
pub async fn sse_events_handler(State(state): State<Arc<ServerState>>) -> Response {
    let prev = state.active_sse_streams.fetch_add(1, Ordering::SeqCst);
    if prev >= MAX_CONCURRENT_SSE_STREAMS {
        state.active_sse_streams.fetch_sub(1, Ordering::SeqCst);
        return ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "SSE_STREAM_LIMIT_REACHED",
            format!("maximum concurrent SSE streams ({MAX_CONCURRENT_SSE_STREAMS}) reached"),
            true,
        )
        .into_response();
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<Event>(32);
    let mut bcast = state.events_tx.subscribe();
    let _ = tx.try_send(
        Event::default().event("connected").data(
            serde_json::json!({
                "schema_version": 1,
                "event": "connected",
                "data": { "api_version": API_CONTRACT_VERSION }
            })
            .to_string(),
        ),
    );

    tokio::spawn(async move {
        loop {
            match bcast.recv().await {
                Ok(payload) => {
                    if tx
                        .send(Event::default().event("p2a").data(payload))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    Sse::new(SseEventStream { rx, state })
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
        .into_response()
}

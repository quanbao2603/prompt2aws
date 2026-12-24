//! Integration tests for Terraform Workbench v2 routes (`GET /workbench/terraform` overrides,
//! `POST /iac/ai-enhance`, and `POST /iac/bundle.zip`).

use std::io::{Cursor, Read as _};
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header::CONTENT_TYPE, Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_security::OsEntropySource;
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;
use zip::ZipArchive;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!(
        "p2a_iacv2_{label}_{}_{}",
        std::process::id(),
        nanos
    ))
}

fn setup_server(
    dir: &std::path::Path,
) -> Result<(Arc<ServerState>, axum::Router, String), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    let cfg = P2aConfig {
        workspace_dir: dir.to_path_buf(),
        db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
        catalog_dir: None,
        ..Default::default()
    };
    let container = AppContainer::build(AppContainerConfig {
        config: cfg,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
        outbound_net_policy_override: None,
        iac_cli_binary: None,
    })?;
    let token = generate_session_token_with(&OsEntropySource)?;
    let state = ServerState::new(container.services(), token.clone(), None);
    state.app.set_workspace_root(dir.to_path_buf());
    let app = build_router(Arc::clone(&state));
    Ok((state, app, token))
}

async fn send_json(
    app: &axum::Router,
    method: &str,
    token: &str,
    uri: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", token);
    let req = match body {
        Some(val) => {
            builder = builder.header("content-type", "application/json");
            builder.body(Body::from(serde_json::to_vec(&val)?))?
        }
        None => builder.body(Body::empty())?,
    };
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await?;
    let parsed: Value = serde_json::from_slice(&bytes)?;
    Ok((status, parsed))
}

async fn create_sample_doc(
    app: &axum::Router,
    token: &str,
    doc_id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut parsed: Value = serde_json::to_value(p2a_schema::parse_yaml(GOLDEN_AWS)?)?;
    parsed["meta"]["id"] = json!(doc_id);
    parsed["document_revision"] = json!(0);
    let (status, _) = send_json(
        app,
        "POST",
        token,
        "/api/v1/documents",
        Some(json!({ "expected_document_revision": null, "summary": "init", "document": parsed })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    Ok(())
}

#[tokio::test]
async fn terraform_workbench_get_applies_overrides_and_ai_enhance_validates_hcl(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("tf_overrides");
    let (_state, app, token) = setup_server(&dir)?;
    let doc_id = "doc_iac_v2";
    create_sample_doc(&app, &token, doc_id).await?;

    let (status, body) = send_json(
        &app,
        "GET",
        &token,
        &format!(
            "/api/v1/documents/{doc_id}/workbench/terraform?region=ap-southeast-1&project_name=orders-prod&environment=production&provider_version=~%3E%205.80&include_default_tags=true&tags=Owner=platform"
        ),
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    let files = &body["bundle"]["files"];
    let providers = files["providers.tf"].as_str().unwrap_or("");
    let variables = files["variables.tf"].as_str().unwrap_or("");
    assert!(providers.contains("default_tags {"));
    assert!(providers.contains("Environment = var.environment"));
    assert!(providers.contains("owner = \"platform\""));
    assert!(providers.contains("~> 5.80"));
    assert!(variables.contains("default = \"ap-southeast-1\""));
    assert!(variables.contains("default = \"orders-prod\""));
    assert!(variables.contains("variable \"environment\""));

    let (status, enhance) = send_json(
        &app,
        "POST",
        &token,
        &format!("/api/v1/documents/{doc_id}/iac/ai-enhance"),
        Some(json!({
            "format": "terraform",
            "instructions": "Upgrade to production readiness",
            "provider": "mock",
            "region": "ap-southeast-1",
            "include_default_tags": true
        })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "body={enhance}");
    let enh = &enhance["enhancement"];
    assert_eq!(enh["requires_approval"], json!(true));
    assert_eq!(enh["mode"], json!("deterministic_mock"));
    assert_eq!(enh["hcl_validation"]["valid"], json!(true));
    assert!(!enh["summary"].as_str().unwrap_or("").is_empty());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn custom_zip_post_builds_archive_and_rejects_traversal(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("zip_post");
    let (_state, app, token) = setup_server(&dir)?;
    let doc_id = "doc_iac_zip";
    create_sample_doc(&app, &token, doc_id).await?;

    let req = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/documents/{doc_id}/iac/bundle.zip"))
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&json!({
            "format": "terraform",
            "files": {
                "main.tf": "resource \"aws_s3_bucket\" \"b\" {}\n",
                "providers.tf": "provider \"aws\" {}\n"
            }
        }))?))?;
    let resp = app.clone().oneshot(req).await?;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("application/zip")));
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await?;
    let mut archive = ZipArchive::new(Cursor::new(bytes.to_vec()))?;
    assert_eq!(archive.len(), 2);
    let mut out = String::new();
    archive.by_name("main.tf")?.read_to_string(&mut out)?;
    assert!(out.contains("aws_s3_bucket"));

    let (status, err) = send_json(
        &app,
        "POST",
        &token,
        &format!("/api/v1/documents/{doc_id}/iac/bundle.zip"),
        Some(json!({ "format": "terraform", "files": { "../evil.tf": "bad" } })),
    )
    .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "err={err}");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn multipage_page_id_and_all_pages_modules_work_across_preview_zip_and_enhance(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("mp_all");
    let (_state, app, token) = setup_server(&dir)?;
    let doc_id = "doc_iac_mp";
    let mut doc = p2a_schema::parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = doc_id.to_string();
    let mut second_page = doc.pages[0].clone();
    second_page.id = "page_second".to_string();
    second_page.name = "Data Tier".to_string();
    let mut second_node = doc.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "lambda_settings")
        .or_else(|| doc.pages[0].topology.nodes.first())
        .cloned()
        .ok_or("golden fixture has no nodes")?;
    second_node.id = "lambda_second".to_string();
    second_node.label = "Orders Worker".to_string();
    second_node.subtitle = Some("Second page function".to_string());
    second_node.parent = None;
    second_page.topology.nodes = vec![second_node];
    second_page.topology.edges = Vec::new();
    doc.pages.push(second_page);

    let parsed: Value = serde_json::to_value(&doc)?;
    let (status, save_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({
            "expected_document_revision": null,
            "approve_destructive": false,
            "summary": "init",
            "document": parsed
        })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "save={save_body}");

    // Page 2 active preview returns Lambda function, not Page 1 resources.
    let (status, page2_body) = send_json(
        &app,
        "GET",
        &token,
        &format!("/api/v1/documents/{doc_id}/workbench/terraform?page_id=page_second"),
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "page2={page2_body}");
    let p2_main = page2_body["bundle"]["files"]["main.tf"]
        .as_str()
        .unwrap_or("");
    assert!(p2_main.contains("aws_lambda_function"));
    assert!(p2_main.contains("lambda_second"));

    // All Pages (Modules) preview emits per-page modules + default_tags + region override.
    let (status, all_body) = send_json(
        &app,
        "GET",
        &token,
        &format!(
            "/api/v1/documents/{doc_id}/workbench/terraform?all_pages=true&region=ap-southeast-1&include_default_tags=true"
        ),
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "all={all_body}");
    let all_files = &all_body["bundle"]["files"];
    assert!(all_files.get("modules/page_main/main.tf").is_some());
    assert!(all_files.get("modules/page_second/main.tf").is_some());
    assert!(all_files["providers.tf"]
        .as_str()
        .unwrap_or("")
        .contains("default_tags"));
    assert!(all_files["variables.tf"]
        .as_str()
        .unwrap_or("")
        .contains("ap-southeast-1"));

    // Multi-page ZIP download succeeds with nested modules/ paths.
    let req = Request::builder()
        .method("GET")
        .uri(format!(
            "/api/v1/documents/{doc_id}/iac/bundle.zip?all_pages=true&include_default_tags=true"
        ))
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .body(Body::empty())?;
    let resp = app.clone().oneshot(req).await?;
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await?;
    let mut archive = ZipArchive::new(Cursor::new(bytes.to_vec()))?;
    let names: Vec<String> = (0..archive.len())
        .filter_map(|i| {
            archive
                .by_index(i)
                .ok()
                .and_then(|f| f.name().ok().map(|s| s.into_owned()))
        })
        .collect();
    assert!(
        names.iter().any(|n| n == "modules/page_second/main.tf"),
        "names={names:?}"
    );

    // AI Enhance on CDK succeeds and returns nested lib/architecture-stack.ts.
    let (status, cdk_enh) = send_json(
        &app,
        "POST",
        &token,
        &format!("/api/v1/documents/{doc_id}/iac/ai-enhance"),
        Some(json!({
            "format": "cdk",
            "provider": "mock"
        })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "cdk={cdk_enh}");
    assert!(cdk_enh["enhancement"]["files"]["lib/architecture-stack.ts"].is_string());
    assert!(cdk_enh["enhancement"]["changed_files"]
        .as_array()
        .is_some_and(|arr| arr
            .iter()
            .any(|v| v.as_str() == Some("lib/architecture-stack.ts"))));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

//! Integration tests for M2B-WEB-P1 server deliverables (`W-P1-3` #2, `W-P1-4`, `W-P1-5`, `M-P1-4` #6).

use std::io::Cursor;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{
    header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE},
    Request, StatusCode,
};
use clap::Parser as _;
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_security::OsEntropySource;
use prompt2aws_server::cli_args::{
    describe_addr_in_use, detect_default_web_dir_in, format_web_canvas_url, validate_server_args,
    ServerArgs,
};
use prompt2aws_server::runtime_descriptor::build_runtime_descriptor;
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
    std::env::temp_dir().join(format!("p2a_wp1_{label}_{}_{}", std::process::id(), nanos))
}

fn setup_server_with_opts(
    dir: &std::path::Path,
    web_dir: Option<PathBuf>,
    catalog_dir: Option<PathBuf>,
) -> Result<(Arc<ServerState>, axum::Router, String), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    let use_embedded_catalog_only = catalog_dir.is_none();
    let cfg = P2aConfig {
        workspace_dir: dir.to_path_buf(),
        db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
        catalog_dir,
        ..Default::default()
    };
    let container = AppContainer::build(AppContainerConfig {
        config: cfg,
        use_in_memory_db: false,
        use_embedded_catalog_only,
        disable_os_keyring: true,
        outbound_net_policy_override: None,
        iac_cli_binary: None,
    })?;
    let token = generate_session_token_with(&OsEntropySource)?;
    let state = ServerState::new(container.services(), token.clone(), web_dir);
    state.app.set_workspace_root(dir.to_path_buf());
    let app = build_router(Arc::clone(&state));
    Ok((state, app, token))
}

fn setup_server_with_web(
    dir: &std::path::Path,
    web_dir: Option<PathBuf>,
) -> Result<(Arc<ServerState>, axum::Router, String), Box<dyn std::error::Error>> {
    setup_server_with_opts(dir, web_dir, None)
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

async fn load_sample_doc(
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
async fn w_p1_pricing_auto_sync_for_all_free_document_skips_network(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("pricing_auto_free");
    let (_state, app, token) = setup_server_with_web(&dir, None)?;
    // Start from the valid golden fixture, then reduce it to one free ECS node.
    let mut parsed: Value = serde_json::to_value(p2a_schema::parse_yaml(GOLDEN_AWS)?)?;
    parsed["meta"]["id"] = json!("ecs_free_doc");
    parsed["document_revision"] = json!(0);
    parsed["pages"] = json!([parsed["pages"][0].clone()]);
    parsed["pages"][0]["topology"]["containers"] = json!([]);
    parsed["pages"][0]["topology"]["edges"] = json!([]);
    parsed["pages"][0]["topology"]["containers"] = json!([
        { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" },
        { "id": "vpc_1", "kind": "vpc", "label": "VPC", "parent": "aws_cloud" }
    ]);
    parsed["pages"][0]["topology"]["edges"] = json!([]);
    parsed["pages"][0]["topology"]["nodes"] = json!([{
        "id": "ecs_cluster",
        "kind": "service",
        "label": "ECS Cluster",
        "parent": "vpc_1",
        "catalog_ref": {
            "catalog_id": "aws-icons",
            "entry_id": "service:containers:amazon-elastic-container-service",
            "kind": "service",
            "category": "containers",
            "slug": "amazon-elastic-container-service",
            "asset": "icons/services/containers/amazon-elastic-container-service.svg"
        }
    }]);
    parsed["pages"][0]["layout_overrides"] = json!([]);
    let (create_status, create_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({ "expected_document_revision": null, "summary": "init", "document": parsed })),
    )
    .await?;
    assert_eq!(
        create_status,
        StatusCode::OK,
        "create failed: {create_body}"
    );

    let (status, body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/pricing/sync",
        Some(json!({
            "regions": ["us-east-1"],
            "document_id": "ecs_free_doc",
            "only_missing": true
        })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "sync failed: {body}");
    assert_eq!(body["sync"]["unchanged"], true);
    assert!(body["sync"]["failed_services"]
        .as_array()
        .is_none_or(|a| a.is_empty()));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p1_4_http_cache_headers_preserve_immutable_assets_and_icons(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("cache_hdr");
    let web_dir = dir.join("web_dist");
    let cat_dir = dir.join("catalog_cache");
    std::fs::create_dir_all(web_dir.join("assets"))?;
    std::fs::create_dir_all(&cat_dir)?;
    std::fs::write(web_dir.join("index.html"), "<html><body>ok</body></html>")?;
    std::fs::write(
        web_dir.join("assets").join("app-abc123.js"),
        "console.log(1);",
    )?;
    let mut generated = p2a_catalog::CatalogRegistry::parse_generated_catalog_json(
        p2a_catalog::EMBEDDED_CATALOG_JSON,
    )
    .map_err(|e| format!("parse embedded catalog: {e}"))?;
    let svg_bytes =
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\"></svg>".to_vec();
    let mut assets = std::collections::BTreeMap::new();
    let mut icon_rel = String::new();
    for icon in &generated.icons {
        for rel in [Some(icon.asset.as_str()), icon.asset_dark.as_deref()]
            .into_iter()
            .flatten()
        {
            let trimmed = rel.trim_start_matches('/').to_string();
            if icon_rel.is_empty() {
                icon_rel = trimmed.clone();
            }
            let disk = cat_dir.join(&trimmed);
            if let Some(parent) = disk.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&disk, &svg_bytes)?;
            assets.insert(trimmed, svg_bytes.clone());
        }
    }
    generated.content_hash = p2a_catalog::compute_catalog_content_hash(&generated, &assets)
        .map_err(|e| format!("compute hash: {e}"))?;
    std::fs::write(
        cat_dir.join("catalog.generated.json"),
        serde_json::to_vec(&generated)?,
    )?;

    let (_state, app, token) = setup_server_with_opts(&dir, Some(web_dir), Some(cat_dir))?;

    // 1. Static hashed asset -> immutable public cache header
    let req_asset = Request::builder()
        .method("GET")
        .uri("/assets/app-abc123.js")
        .header("host", "127.0.0.1:47831")
        .body(Body::empty())?;
    let resp_asset = app.clone().oneshot(req_asset).await?;
    assert_eq!(resp_asset.status(), StatusCode::OK);
    assert_eq!(
        resp_asset
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("public, max-age=31536000, immutable")
    );

    // 2. Catalog icon asset -> middleware must NOT overwrite handler's private, max-age=86400
    let req_icon = Request::builder()
        .method("GET")
        .uri(format!("/api/v1/catalog/icons/{icon_rel}"))
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .body(Body::empty())?;
    let resp_icon = app.clone().oneshot(req_icon).await?;
    assert_eq!(resp_icon.status(), StatusCode::OK);
    assert_eq!(
        resp_icon
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("private, max-age=86400")
    );

    // 3. Regular API JSON without handler Cache-Control still receives default `no-store`
    let req_health = Request::builder()
        .method("GET")
        .uri("/api/v1/health")
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .body(Body::empty())?;
    let resp_health = app.clone().oneshot(req_health).await?;
    assert_eq!(resp_health.status(), StatusCode::OK);
    assert_eq!(
        resp_health
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn w_p1_4_cli_ergonomics_web_dir_autodetect_url_format_and_addr_in_use(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("cli_erg");
    let dist_dir = dir.join("frontend").join("web").join("dist");
    std::fs::create_dir_all(&dist_dir)?;

    // Empty/missing index.html -> None
    assert_eq!(detect_default_web_dir_in(&dir, None, false), None);

    // Valid non-empty index.html -> auto-detected when embed-web is false
    std::fs::write(dist_dir.join("index.html"), "<!doctype html><html></html>")?;
    assert_eq!(
        detect_default_web_dir_in(&dir, None, false),
        Some(dist_dir.clone())
    );
    // Disabled when embed-web is true unless explicit
    assert_eq!(detect_default_web_dir_in(&dir, None, true), None);
    let custom = dir.join("custom");
    assert_eq!(
        detect_default_web_dir_in(&dir, Some(custom.clone()), true),
        Some(custom)
    );

    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 47831);
    assert_eq!(format_web_canvas_url(addr, None), "http://127.0.0.1:47831/");
    assert_eq!(
        format_web_canvas_url(addr, Some("arch_1")),
        "http://127.0.0.1:47831/#doc=arch_1"
    );

    // Runtime descriptor diagnostic on AddrInUse
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let handoff = container.services().proposal_workflow().handoff();
    let desc = build_runtime_descriptor(&dir, addr, false, "srv_test_1", 1_700_000_000)
        .map_err(|e| format!("desc build failed: {e}"))?;
    handoff
        .write_descriptor(&desc)
        .map_err(|e| format!("persist failed: {e}"))?;

    let msg = describe_addr_in_use(&handoff, addr);
    assert!(msg.contains("47831"));
    assert!(msg.contains("http://127.0.0.1:47831/"));
    assert!(msg.contains("--auto-port"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn m_p1_4_server_mcp_cli_flags_validate_and_configure_bridge(
) -> Result<(), Box<dyn std::error::Error>> {
    let args = ServerArgs::try_parse_from([
        "prompt2aws-server",
        "--doc",
        "my_doc",
        "--print-url",
        "--auto-port",
        "--enable-mcp-http",
        "--mcp-profile",
        "reviewer",
        "--mcp-toolsets",
        "core,eca",
        "--mcp-read-only",
        "--mcp-max-active",
        "6",
        "--mcp-deadline-secs",
        "45",
    ])?;
    validate_server_args(&args).map_err(|e| format!("valid args failed: {e}"))?;
    assert_eq!(args.doc.as_deref(), Some("my_doc"));
    assert!(args.print_url);
    assert!(args.auto_port);

    #[cfg(feature = "mcp-http")]
    {
        let dir = unique_temp_dir("mcp_cfg");
        std::fs::create_dir_all(&dir)?;
        let cfg = prompt2aws_server::cli_args::build_mcp_http_config(&args, &dir)
            .map_err(|e| format!("build_mcp_http_config failed: {e}"))?;
        assert!(cfg.read_only);
        assert_eq!(cfg.tool_profile, prompt2aws_mcp::ToolProfile::Reviewer);
        assert!(cfg
            .enabled_toolsets
            .contains(&prompt2aws_mcp::ToolToolset::Core));
        assert!(cfg
            .enabled_toolsets
            .contains(&prompt2aws_mcp::ToolToolset::Eca));
        assert!(!cfg
            .enabled_toolsets
            .contains(&prompt2aws_mcp::ToolToolset::Ai));
        assert_eq!(cfg.max_concurrent_requests, 6);
        assert_eq!(cfg.deadline_secs, 45);
        let _ = std::fs::remove_dir_all(&dir);
    }

    let bad_active = ServerArgs::try_parse_from([
        "prompt2aws-server",
        "--enable-mcp-http",
        "--mcp-max-active",
        "17",
    ])?;
    assert!(validate_server_args(&bad_active).is_err());

    let bad_deadline = ServerArgs::try_parse_from([
        "prompt2aws-server",
        "--enable-mcp-http",
        "--mcp-deadline-secs",
        "4",
    ])?;
    assert!(validate_server_args(&bad_deadline).is_err());

    Ok(())
}

#[tokio::test]
async fn w_p1_3_iac_bundle_zip_endpoint_streams_deterministic_zip(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("iac_zip");
    let (_state, app, token) = setup_server_with_web(&dir, None)?;
    load_sample_doc(&app, &token, "doc_zip_1").await?;

    let req = Request::builder()
        .method("GET")
        .uri("/api/v1/documents/doc_zip_1/iac/bundle.zip?format=terraform")
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .body(Body::empty())?;
    let resp = app.clone().oneshot(req).await?;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/zip")
    );
    let disp = resp
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(disp.contains("attachment;"));
    assert!(disp.contains(".zip"));

    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await?;
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut names = Vec::new();
    for i in 0..archive.len() {
        names.push(archive.by_index(i)?.name()?.to_string());
    }
    assert!(names.iter().any(|n| n == "main.tf"));
    assert!(names.iter().any(|n| n == "providers.tf"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p1_5_workspace_budget_policy_clamps_fails_closed_and_guards_incomplete_pricing(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("budget_pol");
    let (_state, app, token) = setup_server_with_web(&dir, None)?;
    load_sample_doc(&app, &token, "doc_budget_1").await?;

    // 1. Policy absent at startup -> legacy pass-through (`effective_monthly_budget_usd` follows request)
    let (st, pricing_absent) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_budget_1/workbench/pricing?budget=500",
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pricing_absent["effective_monthly_budget_usd"], json!(500.0));
    assert_eq!(pricing_absent["monthly_budget_enforced"], json!(false));

    // 2. Write policy monthly_budget_usd: 100 -> request=500 clamps to 100!
    let policy_dir = dir.join(".prompt2aws");
    std::fs::create_dir_all(&policy_dir)?;
    let policy_file = policy_dir.join("mcp-policy.yaml");
    std::fs::write(
        &policy_file,
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 100.0\n",
    )?;

    let (st, pricing_clamped) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_budget_1/workbench/pricing?budget=500",
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        pricing_clamped["effective_monthly_budget_usd"],
        json!(100.0)
    );
    assert_eq!(pricing_clamped["monthly_budget_enforced"], json!(false));

    // 3. Request budget=1.0 -> tightens to 1.0 & triggers exceeded on both pricing & review!
    let (st, pricing_tight) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_budget_1/workbench/pricing?budget=1.0",
        None,
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pricing_tight["effective_monthly_budget_usd"], json!(1.0));
    // Note: pricing route evaluates status without inventing governance findings
    assert!(pricing_tight.get("findings").is_none());

    let (st_rev, review_tight) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_budget_1/review?budget=1.0",
        None,
    )
    .await?;
    assert_eq!(st_rev, StatusCode::OK);
    assert_eq!(review_tight["effective_monthly_budget_usd"], json!(1.0));
    assert_eq!(review_tight["monthly_budget_enforced"], json!(false));
    let findings = review_tight["bundle"]["review"]["findings"]
        .as_array()
        .ok_or("missing findings")?;
    assert!(findings
        .iter()
        .any(|f| f["rule_id"] == "COST-BUDGET-EXCEEDED-001"));

    // 4. Policy = 0.0 is valid and rejects positive estimate
    std::fs::write(
        &policy_file,
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 0.0\n",
    )?;
    let (st_zero, review_zero) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_budget_1/review",
        None,
    )
    .await?;
    assert_eq!(st_zero, StatusCode::OK);
    assert_eq!(review_zero["effective_monthly_budget_usd"], json!(0.0));

    // 5. Malformed / duplicate / unsupported version fails closed (403)
    std::fs::write(
        &policy_file,
        "schema_version: 99\ngovernance:\n  monthly_budget_usd: 100.0\n",
    )?;
    let (st_bad_ver, err_bad_ver) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_budget_1/review",
        None,
    )
    .await?;
    assert_eq!(st_bad_ver, StatusCode::FORBIDDEN);
    assert_eq!(err_bad_ver["code"], json!("WORKSPACE_POLICY_FAIL_CLOSED"));

    std::fs::write(
        &policy_file,
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 10.0\n  monthly_budget_usd: 20.0\n",
    )?;
    let (st_dup, _) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_budget_1/workbench/pricing",
        None,
    )
    .await?;
    assert_eq!(st_dup, StatusCode::FORBIDDEN);

    // 6. Deleting policy file after a valid load stays sticky fail-closed (never reverts to Absent!)
    std::fs::remove_file(&policy_file)?;
    let (st_deleted, err_deleted) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_budget_1/review",
        None,
    )
    .await?;
    assert_eq!(st_deleted, StatusCode::FORBIDDEN);
    assert_eq!(err_deleted["code"], json!("WORKSPACE_POLICY_FAIL_CLOSED"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p1_5_incomplete_pricing_never_passes_under_budget(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("budget_inc");
    let (_state, app, token) = setup_server_with_web(&dir, None)?;
    let policy_dir = dir.join(".prompt2aws");
    std::fs::create_dir_all(&policy_dir)?;
    std::fs::write(
        policy_dir.join("mcp-policy.yaml"),
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 1000.0\n",
    )?;

    // Replace doc with an unpriced/unknown service so pricing coverage is incomplete
    let mut parsed: Value = serde_json::to_value(p2a_schema::parse_yaml(GOLDEN_AWS)?)?;
    parsed["meta"]["id"] = json!("doc_unpriced");
    parsed["document_revision"] = json!(0);
    parsed["pages"][0]["containers"] = json!([]);
    parsed["pages"][0]["edges"] = json!([]);
    parsed["pages"][0]["annotations"] = json!([]);
    parsed["pages"][0]["nodes"] = json!([{
        "id": "n_unknown",
        "label": "Custom Unpriced Node",
        "catalog_ref": { "provider": "aws", "slug": "custom_unpriced_widget" },
        "metadata": {}
    }]);
    let (st_rep, _) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({ "expected_document_revision": null, "summary": "unpriced", "document": parsed })),
    )
    .await?;
    assert_eq!(st_rep, StatusCode::OK);

    let (st_p, pricing_resp) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_unpriced/workbench/pricing",
        None,
    )
    .await?;
    assert_eq!(st_p, StatusCode::OK);
    assert_ne!(pricing_resp["estimate_status"], json!("complete"));
    assert_ne!(
        pricing_resp["budget_evaluation"]["status"],
        json!("under_limit")
    );
    assert_eq!(
        pricing_resp["monthly_budget_estimate_enforced"],
        json!(false)
    );
    assert_eq!(pricing_resp["monthly_budget_enforced"], json!(false));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn spa_endpoint_routes_serve_bootstrap_html_and_reject_unknown_paths(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("spa_routes");
    let (state, app, _token) = setup_server_with_web(&dir, None)?;
    let mcp_tok = prompt2aws_server::generate_mcp_http_token_with(&OsEntropySource)?;
    state.mcp_bridge.set_mcp_http_token(mcp_tok.clone());

    for valid_uri in [
        "/",
        "/home",
        "/findings",
        "/drift",
        "/terraform",
        "/pricing",
        "/simulation",
        "/discovery",
        "/docs/my_aws_architecture",
        "/docs/my_aws_architecture/canvas",
        "/docs/my_aws_architecture/findings",
        "/docs/my_aws_architecture/pricing",
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(valid_uri)
                    .header("host", "127.0.0.1:47831")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "expected 200 for {valid_uri}"
        );
        let ct = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert!(
            ct.contains("text/html"),
            "expected text/html for {valid_uri}, got {ct}"
        );
        let cc = resp
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert!(
            cc.contains("no-store"),
            "expected no-store for {valid_uri}, got {cc}"
        );
        let csp = resp
            .headers()
            .get(axum::http::header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert!(
            csp.contains("nonce-"),
            "expected CSP nonce for {valid_uri}, got {csp}"
        );
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await?;
        let html = String::from_utf8(bytes.to_vec())?;
        assert!(
            html.contains("window.__P2A_BOOTSTRAP__"),
            "expected bootstrap script for {valid_uri}"
        );
    }

    for not_found_uri in [
        "/docs/my_aws_architecture/unknown_tab",
        "/docs/my_aws_architecture/findings/extra",
        "/docs/..",
        "/docs/.",
        "/nonexistent",
        "/mcp",
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(not_found_uri)
                    .header("host", "127.0.0.1:47831")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(
            resp.status(),
            StatusCode::NOT_FOUND,
            "expected 404 for {not_found_uri}"
        );
    }

    let evil_host_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/docs/my_aws_architecture/findings")
                .header("host", "evil.example")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(evil_host_resp.status(), StatusCode::FORBIDDEN);

    let mcp_tok_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/docs/my_aws_architecture/findings")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-mcp-token", &mcp_tok)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(mcp_tok_resp.status(), StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

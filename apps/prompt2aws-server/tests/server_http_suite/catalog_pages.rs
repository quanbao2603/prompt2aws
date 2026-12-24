use super::support::*;

#[tokio::test]
async fn server_r12c_live_catalog_swap_propagates_to_validator_layout_export_and_ai() {
    use std::collections::BTreeMap;

    use p2a_catalog::{
        compute_catalog_content_hash, SyncedCatalogOutput, GENERATED_CATALOG_SCHEMA_VERSION,
    };
    use p2a_infrastructure::{write_staged_catalog, P2aConfig};
    use p2a_schema::catalog::{
        CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
    };
    use p2a_schema::CatalogEntryKind;

    let root = std::env::temp_dir().join(format!(
        "p2a_server_r12c_live_catalog_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let ws_dir = root.join("workspace");
    let cat_dir = root.join("icons_cache");
    let _ = std::fs::create_dir_all(&ws_dir);

    let cfg = AppContainerConfig {
        config: P2aConfig {
            workspace_dir: ws_dir,
            catalog_dir: Some(cat_dir.clone()),
            ..Default::default()
        },
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: true,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    };
    let container = AppContainer::build(cfg)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    let app = build_router(Arc::clone(&state));

    let initial_hash = container
        .services
        .catalog
        .snapshot()
        .catalog()
        .content_hash
        .clone();

    // 1. Seed a document containing a brand-new synthetic AWS service NOT present in the embedded catalog.
    let doc_yaml = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "live_cat_doc"
  title: "Live Catalog Swap Verification"
  default_region: "us-east-1"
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
      nodes:
        - id: "quantum_node"
          label: "Amazon Quantum Ledger V2"
          parent: "aws_cloud"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:custom-quantum:amazon-quantum-ledger-v2"
            kind: "service"
            category: "custom-quantum"
            slug: "amazon-quantum-ledger-v2"
            asset: "icons/services/custom-quantum/amazon-quantum-ledger-v2.svg"
      edges: []
"#;
    let doc = parse_yaml(doc_yaml).ok().unwrap_or_else(|| unreachable!());
    // Saving a doc with an unknown catalog entry through POST /api/v1/documents is blocked with 422 before catalog swap.
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Seed live catalog doc",
                        "document": doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Seed directly into DocumentRepository to verify pre-swap /layout and /export blocking vs post-swap pass.
    assert!(container
        .services()
        .seed_raw_document_for_test(None, &doc, 1_700_000_000)
        .is_ok());

    // Also seed a baseline valid doc (`aws-lambda`) to verify pre-swap vs post-swap export & AI provenance.
    let base_yaml = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "live_cat_base_doc"
  title: "Live Catalog Baseline Doc"
  default_region: "us-east-1"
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
      nodes:
        - id: "fn_base"
          label: "AWS Lambda"
          parent: "aws_cloud"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            category: "compute"
            slug: "aws-lambda"
            asset: "icons/services/compute/aws-lambda.svg"
      edges: []
"#;
    let base_doc = parse_yaml(base_yaml).ok().unwrap_or_else(|| unreachable!());
    let save_base = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Seed baseline lambda doc",
                        "document": base_doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_base.status(), StatusCode::OK);

    // 2. BEFORE live catalog swap:
    //    - /health is metadata-only
    //    - /catalog/search does not find amazon-quantum-ledger-v2
    //    - /catalog/icons returns 404
    //    - /layout & /export on live_cat_doc are BLOCKED with 422 APP_VALIDATION_BLOCKED (unknown catalog entry)
    //    - /export & /ai/propose on live_cat_base_doc record initial_hash + ICON_FALLBACK_USED
    let health_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let health_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(health_before.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(health_before_json["catalog_asset_mode"], "metadata-only");

    let search_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/search?q=amazon-quantum-ledger-v2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let search_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(search_before.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        search_before_json["results"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(99),
        0
    );

    let icon_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/icons/icons/services/custom-quantum/amazon-quantum-ledger-v2.svg")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(icon_before.status(), StatusCode::NOT_FOUND);

    let layout_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/live_cat_doc/layout")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_before.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let layout_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(layout_before.into_body(), 512 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_before_json["code"], "APP_VALIDATION_BLOCKED");

    let export_blocked = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "svg" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(export_blocked.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let export_before = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_base_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "svg" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(export_before.status(), StatusCode::OK);
    let export_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(export_before.into_body(), 512 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        export_before_json["provenance"]["catalog_content_hash"],
        initial_hash
    );
    assert!(export_before_json["warnings"]
        .to_string()
        .contains("ICON_FALLBACK_USED"));

    let ai_before = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Add worker Lambda",
                        "provider": "mock",
                        "max_heal_rounds": 1
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ai_before.status(), StatusCode::OK);
    let ai_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ai_before.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_ne!(
        ai_before_json["status"], "ready_for_approval",
        "AI propose against unknown catalog service MUST NOT be ready_for_approval before live catalog swap"
    );

    // 3. Stage a verified local catalog cache containing `amazon-quantum-ledger-v2` + `aws-lambda` + `sqs`
    //    and atomically reload through `CatalogService::reload_from_cache()` (exact swap path used by /catalog/sync).
    let quantum_svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><circle cx="24" cy="24" r="20" id="p2a-live-quantum-v2"/></svg>"#;
    let generic_svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><rect width="48" height="48"/></svg>"#;
    let mut assets = BTreeMap::new();
    assets.insert(
        "icons/services/custom-quantum/amazon-quantum-ledger-v2.svg".to_string(),
        quantum_svg.to_vec(),
    );
    assets.insert(
        "icons/services/compute/aws-lambda.svg".to_string(),
        generic_svg.to_vec(),
    );
    assets.insert(
        "icons/services/application-integration/amazon-simple-queue-service.svg".to_string(),
        generic_svg.to_vec(),
    );
    let mut next_catalog = GeneratedCatalog {
        schema_version: GENERATED_CATALOG_SCHEMA_VERSION,
        source: CatalogSource {
            page_url: "https://aws.amazon.com/architecture/icons/".to_string(),
            archive_url: None,
            archive_sha256: "sha256:r12c-live-swap-archive".to_string(),
            release_date: Some("2099-01-15".to_string()),
            retrieved_at: None,
        },
        content_hash: String::new(),
        counts: CatalogCounts {
            categories: 3,
            services: 3,
            resources: 0,
            groups: 0,
        },
        categories: vec![
            CatalogCategory {
                slug: "custom-quantum".to_string(),
                name: "Custom Quantum".to_string(),
            },
            CatalogCategory {
                slug: "compute".to_string(),
                name: "Compute".to_string(),
            },
            CatalogCategory {
                slug: "application-integration".to_string(),
                name: "Application Integration".to_string(),
            },
        ],
        icons: vec![
            CatalogIconEntry {
                id: "service:custom-quantum:amazon-quantum-ledger-v2".to_string(),
                kind: CatalogEntryKind::Service,
                name: "Amazon Quantum Ledger V2".to_string(),
                full_name: Some("Amazon Quantum Ledger V2".to_string()),
                slug: "amazon-quantum-ledger-v2".to_string(),
                category: Some("custom-quantum".to_string()),
                service_entry_id: None,
                aka: Some("QLDBv2".to_string()),
                asset: "icons/services/custom-quantum/amazon-quantum-ledger-v2.svg".to_string(),
                asset_dark: None,
            },
            CatalogIconEntry {
                id: "service:compute:aws-lambda".to_string(),
                kind: CatalogEntryKind::Service,
                name: "AWS Lambda".to_string(),
                full_name: Some("AWS Lambda".to_string()),
                slug: "aws-lambda".to_string(),
                category: Some("compute".to_string()),
                service_entry_id: None,
                aka: Some("Lambda".to_string()),
                asset: "icons/services/compute/aws-lambda.svg".to_string(),
                asset_dark: None,
            },
            CatalogIconEntry {
                id: "service:application-integration:amazon-simple-queue-service".to_string(),
                kind: CatalogEntryKind::Service,
                name: "Amazon Simple Queue Service".to_string(),
                full_name: Some("Amazon Simple Queue Service".to_string()),
                slug: "amazon-simple-queue-service".to_string(),
                category: Some("application-integration".to_string()),
                service_entry_id: None,
                aka: Some("SQS".to_string()),
                asset: "icons/services/application-integration/amazon-simple-queue-service.svg"
                    .to_string(),
                asset_dark: None,
            },
        ],
    };
    next_catalog.content_hash = compute_catalog_content_hash(&next_catalog, &assets)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let new_hash = next_catalog.content_hash.clone();
    assert_ne!(new_hash, initial_hash);

    let synced_out = SyncedCatalogOutput {
        catalog: next_catalog,
        assets,
    };
    assert!(write_staged_catalog(&cat_dir, &synced_out).is_ok());
    if let Ok(mut guard) = container.catalog_root.write() {
        *guard = Some(cat_dir.clone());
    }
    let reloaded = container
        .services
        .catalog
        .reload_from_cache()
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(reloaded.content_hash, new_hash);

    // 4. AFTER live catalog swap (ZERO server restart!): EVERY route observes the new catalog immediately!
    let health_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let health_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(health_after.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(health_after_json["catalog_asset_mode"], "with-assets");
    assert_eq!(health_after_json["catalog_release_date"], "2099-01-15");

    let search_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/search?q=amazon-quantum-ledger-v2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let search_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(search_after.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(search_after_json["content_hash"], new_hash);
    assert_eq!(
        search_after_json["results"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0),
        1
    );

    let icon_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/icons/icons/services/custom-quantum/amazon-quantum-ledger-v2.svg")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(icon_after.status(), StatusCode::OK);
    let icon_after_text = String::from_utf8_lossy(
        &axum::body::to_bytes(icon_after.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(icon_after_text.contains("p2a-live-quantum-v2"));

    // Validator + Layout immediately resolve the newly synced service with ZERO unknown-catalog warnings!
    let layout_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/live_cat_doc/layout")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_after.status(), StatusCode::OK);
    let layout_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(layout_after.into_body(), 512 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let after_issues_str = layout_after_json["validation"]["issues"].to_string();
    assert!(
        !after_issues_str.contains("UNKNOWN_CATALOG_ENTRY")
            && !after_issues_str.contains("\"severity\":\"error\""),
        "validator/layout MUST immediately recognize newly synced catalog entry without blocking error; got: {after_issues_str}"
    );
    assert!(
        after_issues_str.contains("VALIDATOR_UNKNOWN_CURATED_RULE"),
        "newly synced icon without curated rule should emit fallback warning; got: {after_issues_str}"
    );

    // Export immediately uses live catalog + verified SVG icon (NO ICON_FALLBACK_USED warning, new catalog_content_hash)!
    let export_after = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "svg" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(export_after.status(), StatusCode::OK);
    let export_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(export_after.into_body(), 512 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        export_after_json["provenance"]["catalog_content_hash"],
        new_hash
    );
    let after_warnings_str = export_after_json["warnings"].to_string();
    assert!(
        !after_warnings_str.contains("\"element_id\":\"quantum_node\""),
        "SVG export MUST immediately embed newly synced quantum_node icon without fallback; warnings={after_warnings_str}"
    );
    let svg_data = export_after_json["content"]["data"]
        .as_str()
        .unwrap_or_default();
    assert!(
        svg_data.contains("<symbol") && svg_data.contains("cx=\"24\""),
        "SVG export MUST inline sanitized synced icon <symbol> markup"
    );

    // AI propose immediately reads the live catalog snapshot so the previously-blocked doc now heals to ready_for_approval!
    let ai_after = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Add worker Lambda",
                        "provider": "mock",
                        "max_heal_rounds": 1
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ai_after.status(), StatusCode::OK);
    let ai_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ai_after.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        ai_after_json["status"], "ready_for_approval",
        "AI propose MUST immediately succeed after live catalog swap; resp={ai_after_json}"
    );
    assert!(ai_after_json["proposed_document"].is_object());
    assert!(ai_after_json["preview_layout"].is_object());

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn bootstrap_index_emits_security_headers_and_matching_csprng_script_nonce() {
    let (app, token) = make_test_app();

    let extract_nonce = |csp: &str| -> String {
        let prefix = "script-src 'self' 'nonce-";
        let start = csp
            .find(prefix)
            .map(|idx| idx + prefix.len())
            .unwrap_or_else(|| unreachable!());
        let rest = &csp[start..];
        let end = rest.find('\'').unwrap_or_else(|| unreachable!());
        rest[..end].to_string()
    };

    // Request 1: fallback shell
    let resp1 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp1.status(), StatusCode::OK);
    assert_eq!(
        resp1
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        resp1
            .headers()
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    let csp1 = resp1
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let nonce1 = extract_nonce(&csp1);
    assert_eq!(nonce1.len(), 32);
    assert!(nonce1
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    let expected_csp1 = format!(
        "default-src 'self'; script-src 'self' 'nonce-{nonce1}'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'"
    );
    assert_eq!(csp1, expected_csp1);

    let body1 = String::from_utf8(
        axum::body::to_bytes(resp1.into_body(), 128 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!())
            .to_vec(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let expected_script1 = format!(
        "<script nonce=\"{nonce1}\">window.__P2A_BOOTSTRAP__={{apiVersion:\"v1\",token:\"{token}\"}};</script>"
    );
    assert!(
        body1.contains(&expected_script1),
        "bootstrap HTML must attach matching CSPRNG nonce to injected bootstrap script; body={body1}"
    );

    // Request 2: must produce a distinct CSPRNG nonce on every GET /
    let resp2 = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp2.status(), StatusCode::OK);
    let csp2 = resp2
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let nonce2 = extract_nonce(&csp2);
    assert_ne!(
        nonce1, nonce2,
        "each GET / must generate a fresh CSPRNG nonce"
    );

    // Static web_dir index.html path must also emit matching CSP + nonce + X-Frame-Options: DENY
    let web_dir = std::env::temp_dir().join(format!("p2a_csp_web_dir_{nonce1}"));
    let _ = std::fs::create_dir_all(&web_dir);
    let write_res = std::fs::write(
        web_dir.join("index.html"),
        "<!doctype html><html><head><title>App</title></head><body><script type=\"module\" src=\"/assets/index.js\"></script></body></html>",
    );
    assert!(write_res.is_ok());

    let container = AppContainer::in_memory_with_workspace(&web_dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let static_token = fresh_token();
    let static_state = ServerState::new(
        container.services(),
        static_token.clone(),
        Some(web_dir.clone()),
    );
    let static_app = build_router(static_state);

    let resp3 = static_app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp3.status(), StatusCode::OK);
    assert_eq!(
        resp3
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    let csp3 = resp3
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let nonce3 = extract_nonce(&csp3);
    let body3 = String::from_utf8(
        axum::body::to_bytes(resp3.into_body(), 128 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!())
            .to_vec(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(body3.contains(&format!(
        "<script nonce=\"{nonce3}\">window.__P2A_BOOTSTRAP__={{apiVersion:\"v1\",token:\"{static_token}\"}};</script></head>"
    )));

    let _ = std::fs::remove_dir_all(&web_dir);
}

#[tokio::test]
async fn server_catalog_metadata_endpoint_returns_authoritative_rules_and_builtin_containers() {
    let (app, token) = make_test_app();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/metadata")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let json: serde_json::Value = serde_json::from_slice(&body)
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert_eq!(json["api_version"], "v1");
    assert_eq!(
        json["container_allowed_parents"]["aws_cloud"],
        serde_json::json!(["root"])
    );
    assert_eq!(
        json["container_allowed_parents"]["private_subnet"],
        serde_json::json!(["vpc", "availability_zone"])
    );
    assert!(json["container_allowed_parents"]["component_group"].is_null());

    let services = json["services"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert!(!services.is_empty());
    let s3 = services
        .iter()
        .find(|s| s["slug"] == "amazon-simple-storage-service")
        .unwrap_or_else(|| unreachable!());
    assert!(s3["description"]
        .as_str()
        .is_some_and(|d| !d.trim().is_empty()));
    assert!(s3["semantic_tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|t| t == "storage")));

    let quick_slugs = json["quick_connect_slugs"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert!(quick_slugs.iter().any(|s| s == "aws-lambda"));
    assert!(quick_slugs
        .iter()
        .any(|s| s == "amazon-simple-storage-service"));

    let builtins = json["builtin_containers"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert!(builtins.len() >= 8);
    let aws_cloud = builtins
        .iter()
        .find(|c| c["kind"] == "aws_cloud")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(aws_cloud["asset"], "icons/groups/aws-cloud-logo_dark.svg");
    assert_eq!(aws_cloud["asset_dark"], "icons/groups/aws-cloud-logo.svg");
    for expected_kind in [
        "aws_cloud",
        "region",
        "vpc",
        "public_subnet",
        "private_subnet",
        "availability_zone",
        "security_group",
        "component_group",
    ] {
        assert!(
            builtins.iter().any(|c| c["kind"] == expected_kind),
            "missing builtin container kind '{expected_kind}'"
        );
    }
}

#[tokio::test]
async fn server_atomic_add_element_and_auto_layout_commands_enforce_single_revision_and_aws_scope()
{
    let (app, token) = make_test_app();
    let doc_yaml = r#"
schema_version: 1
meta:
  id: "r15a_atomic_doc"
  title: "R15a Atomic Commands"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc_main", kind: "vpc", label: "VPC", parent: "aws_cloud" }
        - { id: "priv_sub", kind: "private_subnet", label: "Private Subnet", parent: "vpc_main" }
      nodes:
        - id: "ec2_app"
          label: "App Server"
          parent: "priv_sub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:amazon-ec2", kind: "service", category: "compute", slug: "amazon-ec2" }
      edges: []
"#;
    let doc = parse_yaml(doc_yaml).ok().unwrap_or_else(|| unreachable!());

    // 1. Save initial document (revision 0, 1 version).
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Initial seed",
                        "document": doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);

    // Fetch initial layout so we know priv_sub's exact bounding box.
    let layout_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/r15a_atomic_doc/layout")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_resp.status(), StatusCode::OK);
    let layout_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(layout_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let priv_rect = &layout_json["layouts"][0]["containers"]["priv_sub"]["outer_rect"];
    let inside_x = priv_rect["x"].as_f64().unwrap_or(100.0) + 24.0;
    let inside_y = priv_rect["y"].as_f64().unwrap_or(100.0) + 32.0;

    // 2. POST /commands/add-element with quick_connect_from (from priv_sub EC2 -> S3):
    // AWS scope validator automatically falls back up from priv_sub/vpc to aws_cloud in +1 rev!
    let add_s3_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_atomic_doc/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "element_type": "node",
                        "slug": "s3",
                        "quick_connect_from": {
                            "source_node_id": "ec2_app",
                            "edge_label": "PutObject"
                        },
                        "pin_position": { "x": inside_x + 4.0, "y": inside_y + 4.0 }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_s3_resp.status(), StatusCode::OK);
    let add_s3_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_s3_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_s3_json["summary"]["document_revision"], 1);
    let added_s3_id = add_s3_json["added_id"].as_str().unwrap_or_default();
    assert!(add_s3_json["added_edge_id"]
        .as_str()
        .is_some_and(|e| !e.is_empty()));
    let s3_node = add_s3_json["document"]["pages"][0]["topology"]["nodes"]
        .as_array()
        .unwrap_or_else(|| unreachable!())
        .iter()
        .find(|n| n["id"] == added_s3_id)
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        s3_node["parent"], "aws_cloud",
        "S3 quick-connected from private_subnet must fall back cleanly to aws_cloud"
    );
    // ONLY the newly added node is pinned; untouched nodes/containers have ZERO overrides!
    let pinned_nodes_after_s3 = add_s3_json["document"]["pages"][0]["layout_overrides"]["nodes"]
        .as_object()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(pinned_nodes_after_s3.len(), 1);
    assert!(pinned_nodes_after_s3.contains_key(added_s3_id));
    assert!(
        add_s3_json["document"]["pages"][0]["layout_overrides"]["containers"].is_null()
            || add_s3_json["document"]["pages"][0]["layout_overrides"]["containers"]
                .as_object()
                .is_some_and(|m| m.is_empty())
    );

    // 3. Read current priv_sub rect (rev 1) and add a root-level EC2 pinned strictly inside priv_sub,
    // PLUS a root-level S3 pinned strictly inside priv_sub (pins.rs keeps priv_sub & aws_cloud stable!).
    let priv_rect_rev1 = &add_s3_json["layouts"][0]["containers"]["priv_sub"]["outer_rect"];
    let cur_inside_x = priv_rect_rev1["x"].as_f64().unwrap_or(100.0) + 24.0;
    let cur_inside_y = priv_rect_rev1["y"].as_f64().unwrap_or(100.0) + 32.0;

    let add_ec2_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_atomic_doc/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "element_type": "node",
                        "catalog_entry_id": "service:compute:amazon-ec2",
                        "pin_position": { "x": cur_inside_x, "y": cur_inside_y }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_ec2_resp.status(), StatusCode::OK);
    let add_ec2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_ec2_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_ec2_json["summary"]["document_revision"], 2);
    assert_eq!(add_ec2_json["added_type"], "node");
    assert!(add_ec2_json["added_edge_id"].is_null());
    let added_ec2_id = add_ec2_json["added_id"].as_str().unwrap_or_default();
    assert!(!added_ec2_id.is_empty());

    let add_root_s3_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_atomic_doc/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 2,
                        "element_type": "node",
                        "catalog_entry_id": "service:storage:amazon-simple-storage-service",
                        "pin_position": { "x": cur_inside_x + 4.0, "y": cur_inside_y + 4.0 }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_root_s3_resp.status(), StatusCode::OK);
    let add_root_s3_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_root_s3_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_root_s3_json["summary"]["document_revision"], 3);
    let added_root_s3_id = add_root_s3_json["added_id"].as_str().unwrap_or_default();
    assert!(!added_root_s3_id.is_empty());

    // 4. Verify container hierarchy validation via Rust on empty container doc (private_subnet without VPC -> 422).
    let empty_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "r15a_no_vpc", title: "No VPC" }
pages:
  - id: "p1"
    name: "P1"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
"#,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "document": empty_doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bad_subnet_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_no_vpc/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "element_type": "container",
                        "container_kind": "private_subnet"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_subnet_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_subnet_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bad_subnet_resp.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        bad_subnet_json["code"],
        "VALIDATOR_INVALID_CONTAINER_HIERARCHY"
    );

    // 5. POST /commands/auto-layout on r15a_atomic_doc (rev 3 -> rev 4):
    // - Root-level EC2 pinned visually inside priv_sub is adopted into priv_sub!
    // - Root-level S3 pinned visually inside priv_sub falls back cleanly up the enclosing chain
    //   (priv_sub rejected -> vpc_main rejected -> aws_cloud accepted)!
    // - All layout_overrides are cleared in ONE single revision bump!
    let auto_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_atomic_doc/commands/auto-layout")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 3
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(auto_resp.status(), StatusCode::OK);
    let auto_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(auto_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(auto_json["summary"]["document_revision"], 4);
    assert_eq!(auto_json["adopted_count"], 2);
    let nodes_after = auto_json["document"]["pages"][0]["topology"]["nodes"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    let ec2_after = nodes_after
        .iter()
        .find(|n| n["id"] == added_ec2_id)
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        ec2_after["parent"], "priv_sub",
        "visually contained EC2 node must be adopted into priv_sub by auto-layout"
    );
    let root_s3_after = nodes_after
        .iter()
        .find(|n| n["id"] == added_root_s3_id)
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        root_s3_after["parent"], "aws_cloud",
        "visually contained S3 inside priv_sub must fall back up enclosing chain to aws_cloud"
    );
    assert!(
        auto_json["document"]["pages"][0]["layout_overrides"].is_null()
            || auto_json["document"]["pages"][0]["layout_overrides"]["nodes"].is_null(),
        "auto-layout must clear manual layout_overrides"
    );

    // Confirm exact version count: 1 initial + 1 quick-connect S3 + 1 add EC2 + 1 add root S3 + 1 auto-layout = 5 versions!
    let ver_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/r15a_atomic_doc/versions")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ver_resp.status(), StatusCode::OK);
    let ver_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ver_resp.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        ver_json["versions"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        5,
        "each atomic command must create strictly +1 version snapshot for 1-step Undo"
    );
}

#[tokio::test]
async fn server_u5_multipage_crud_page_scoped_queries_approval_and_last_page_guard() {
    let (app, token) = make_test_app();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Save Golden AWS document (single page: page_main, rev 0)
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Initial multi-page seed",
                        "document": doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);

    // 2. Blocking deletion of sole remaining page even with approved=true -> 400 APP_CANNOT_DELETE_LAST_PAGE
    let last_del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_main")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(last_del_resp.status(), StatusCode::BAD_REQUEST);
    let last_del_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(last_del_resp.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(last_del_json["code"], "APP_CANNOT_DELETE_LAST_PAGE");

    // 3. Create page 2 via POST /pages (rev 0 -> rev 1)
    let add_page_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "name": "Disaster Recovery",
                        "direction": "TB"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_page_resp.status(), StatusCode::OK);
    let add_page_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_page_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_page_json["page_id"], "page_2");
    assert_eq!(add_page_json["document_revision"], 1);
    assert_eq!(
        add_page_json["document"]["pages"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        2
    );

    // 4. Rename page_2 via PATCH /pages/page_2 (rev 1 -> rev 2)
    let rename_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "name": "DR Failover Region"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rename_resp.status(), StatusCode::OK);
    let rename_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(rename_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(rename_json["document_revision"], 2);
    assert_eq!(
        rename_json["document"]["pages"][1]["name"],
        "DR Failover Region"
    );

    // 5. Add an S3 node specifically onto page_2 (rev 2 -> rev 3) so page_2 is non-empty and distinct
    let add_elem_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 2,
                        "page_id": "page_2",
                        "element_type": "node",
                        "catalog_entry_id": "service:storage:amazon-simple-storage-service",
                        "label": "DR Backup Bucket"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_elem_resp.status(), StatusCode::OK);
    let add_elem_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_elem_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_elem_json["summary"]["document_revision"], 3);

    // 6. Verify ?page_id=page_2 scoping on /layout, /review, /workbench/terraform, and /export (plus 404 on unknown)
    let layout_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/layout?page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_p2.status(), StatusCode::OK);
    let layout_p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(layout_p2.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let layouts_arr = layout_p2_json["layouts"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layouts_arr.len(), 1);
    assert_eq!(layouts_arr[0]["page_id"], "page_2");
    assert_eq!(
        layouts_arr[0]["nodes"]
            .as_object()
            .unwrap_or_else(|| unreachable!())
            .len(),
        1
    );

    let layout_missing = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/layout?page_id=no_such_page")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_missing.status(), StatusCode::NOT_FOUND);

    let review_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/review?page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(review_p2.status(), StatusCode::OK);
    let review_p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(review_p2.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let review_all = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/review")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(review_all.status(), StatusCode::OK);
    let review_all_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(review_all.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        review_p2_json["bundle"]["pricing"]["line_items"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        1,
        "review?page_id=page_2 must only evaluate page_2"
    );
    assert!(
        review_all_json["bundle"]["pricing"]["line_items"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len()
            > 1
    );

    let review_missing = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/review?page_id=no_such_page")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(review_missing.status(), StatusCode::NOT_FOUND);

    let tf_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/workbench/terraform?page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_p2.status(), StatusCode::OK);
    let tf_p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(tf_p2.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_p2_json["bundle"]["provenance"]["page_id"], "page_2");
    assert!(tf_p2_json["bundle"]["files"]["main.tf"]
        .as_str()
        .unwrap_or_default()
        .contains("aws_s3_bucket"));

    let export_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/export?page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "format": "svg"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(export_p2.status(), StatusCode::OK);
    let export_p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(export_p2.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let svg_data = export_p2_json["content"]["data"]
        .as_str()
        .unwrap_or_default();
    assert!(svg_data.contains("DR Backup Bucket"));
    assert!(!svg_data.contains("CloudFront"));

    // 7. Reject deleting non-empty page_2 without approval (428) or with forged token (403)
    let unapproved_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 3,
                        "approved": false
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(unapproved_del.status(), StatusCode::PRECONDITION_REQUIRED);

    let forged_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 3,
                        "approved": true,
                        "approval_token": {
                            "token_id": "tok_forged",
                            "proposal_id": "delete_page:page_2",
                            "action": "delete_container_with_children",
                            "actor": { "kind": "web_user" },
                            "document_id": "golden_aws_workload_discovery",
                            "expected_revision": 3,
                            "topology_fingerprint": "sha256:bad",
                            "expires_at_epoch_secs": 9999999999u64,
                            "nonce": "bad-nonce",
                            "signature": "0000"
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(forged_del.status(), StatusCode::FORBIDDEN);

    // 8. Approved delete of non-empty page_2 succeeds (rev 3 -> rev 4)
    let approved_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 3,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(approved_del.status(), StatusCode::OK);
    let approved_del_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(approved_del.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(approved_del_json["document_revision"], 4);
    assert_eq!(
        approved_del_json["document"]["pages"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        1
    );

    // 9. Add empty page_2 (rev 4 -> rev 5) and delete it WITHOUT approved=true (allowed because empty!)
    let add_empty_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 4,
                        "name": "Scratch Page"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_empty_resp.status(), StatusCode::OK);

    let del_empty_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 5
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(del_empty_resp.status(), StatusCode::OK);
    let del_empty_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(del_empty_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(del_empty_json["document_revision"], 6);
    assert_eq!(
        del_empty_json["document"]["pages"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        1
    );
}

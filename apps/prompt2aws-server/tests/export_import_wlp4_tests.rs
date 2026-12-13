//! HTTP integration tests for canonical export, ZIP bundles, and IaC layout preview (`WLP-4`).

use std::io::{Cursor, Read as _};

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use p2a_application::MAX_IAC_PREVIEW_BYTES;
use p2a_infrastructure::AppContainer;
use p2a_schema::{fingerprint_topology, parse_json, parse_yaml};
use prompt2aws_server::{build_router, generate_session_token, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;
use zip::ZipArchive;

fn setup_server(
    tag: &str,
) -> Result<(axum::Router, String, std::path::PathBuf), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_wlp4_srv_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let token = generate_session_token()?;
    let state = ServerState::new(container.services(), token.clone(), None);
    Ok((build_router(state), token, dir))
}

type ServerHarness = (
    axum::Router,
    std::sync::Arc<p2a_application::AppServices>,
    String,
    std::path::PathBuf,
);

fn setup_server_with_services(tag: &str) -> Result<ServerHarness, Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_wlp4_srv_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    let token = generate_session_token()?;
    let state = ServerState::new(std::sync::Arc::clone(&services), token.clone(), None);
    Ok((build_router(state), services, token, dir))
}

async fn post_json(
    app: &axum::Router,
    token: &str,
    uri: &str,
    body: Value,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", token)
                .body(Body::from(body.to_string()))?,
        )
        .await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024).await?;
    let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, val))
}

async fn seed_multipage_doc(
    app: &axum::Router,
    token: &str,
    doc_id: &str,
    pages: usize,
) -> Result<String, Box<dyn std::error::Error>> {
    let (status, created) = post_json(
        app,
        token,
        "/api/v1/documents/from-sample",
        json!({
            "sample_id": "shorthand_single_page",
            "document_id": doc_id,
            "title": "WLP4 Multi Page"
        }),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    let mut doc: p2a_schema::ArchitectureDocument =
        serde_json::from_value(created["document"].clone())?;
    let base_page = doc.pages[0].clone();
    for idx in 2..=pages {
        let mut p = base_page.clone();
        p.id = format!("page_{idx}");
        p.name = format!("Page {idx}");
        doc.pages.push(p);
    }
    let rev = doc.document_revision;
    doc.document_revision = rev + 1;
    let (save_status, _) = post_json(
        app,
        token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": rev,
            "summary": "Add extra pages",
            "document": doc
        }),
    )
    .await?;
    assert_eq!(save_status, StatusCode::OK);
    Ok(fingerprint_topology(&doc)?)
}

#[tokio::test]
async fn server_export_yaml_json_and_drawio_multipage() -> Result<(), Box<dyn std::error::Error>> {
    let (app, token, dir) = setup_server("export_formats")?;
    let expected_fp = seed_multipage_doc(&app, &token, "wlp4_doc", 3).await?;

    // YAML export.
    let (st_yaml, yaml_body) = post_json(
        &app,
        &token,
        "/api/v1/documents/wlp4_doc/export",
        json!({ "format": "yaml" }),
    )
    .await?;
    assert_eq!(st_yaml, StatusCode::OK);
    assert_eq!(yaml_body["format"], "yaml");
    assert_eq!(yaml_body["validation_gate"], "warn");
    assert!(yaml_body["validation"].is_object());
    let yaml_text = yaml_body["content"]["data"]
        .as_str()
        .ok_or("missing yaml content")?;
    assert_eq!(fingerprint_topology(&parse_yaml(yaml_text)?)?, expected_fp);

    // JSON export.
    let (st_json, json_body) = post_json(
        &app,
        &token,
        "/api/v1/documents/wlp4_doc/export",
        json!({ "format": "json" }),
    )
    .await?;
    assert_eq!(st_json, StatusCode::OK);
    assert_eq!(json_body["format"], "json");
    let json_text = json_body["content"]["data"]
        .as_str()
        .ok_or("missing json content")?;
    assert_eq!(fingerprint_topology(&parse_json(json_text)?)?, expected_fp);

    // Multi-page Draw.io export.
    let (st_dio, dio_body) = post_json(
        &app,
        &token,
        "/api/v1/documents/wlp4_doc/export",
        json!({ "format": "drawio_multipage" }),
    )
    .await?;
    assert_eq!(st_dio, StatusCode::OK);
    assert_eq!(dio_body["format"], "drawio_multipage");
    assert_eq!(dio_body["provenance"]["page_id"], "*");
    let xml = dio_body["content"]["data"]
        .as_str()
        .ok_or("missing drawio xml")?;
    assert_eq!(xml.matches("<diagram ").count(), 3);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn server_export_bundle_svg_and_png_zip_and_bounds() -> Result<(), Box<dyn std::error::Error>>
{
    let (app, token, dir) = setup_server("export_bundle")?;
    seed_multipage_doc(&app, &token, "wlp4_bundle", 3).await?;

    for (fmt, expected_ext) in [("svg_zip", ".svg"), ("png_zip", ".png")] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/documents/wlp4_bundle/export-bundle")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        json!({ "format": fmt, "theme": "aws_official", "scale": 1.5 }).to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/zip")
        );
        let zip_bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await?;
        let mut archive = ZipArchive::new(Cursor::new(zip_bytes.to_vec()))?;
        assert_eq!(archive.len(), 4);

        let mut manifest_raw = String::new();
        archive
            .by_name("manifest.json")?
            .read_to_string(&mut manifest_raw)?;
        let manifest: Value = serde_json::from_str(&manifest_raw)?;
        assert_eq!(manifest["document_id"], "wlp4_bundle");
        assert_eq!(manifest["format"], fmt);
        assert_eq!(manifest["pages"].as_array().map(|a| a.len()), Some(3));
        for page_entry in manifest["pages"].as_array().ok_or("pages array")? {
            let fname = page_entry["filename"].as_str().ok_or("filename")?;
            assert!(fname.starts_with("page-0"));
            assert!(fname.ends_with(expected_ext));
            assert!(!fname.contains(".."));
            assert!(!fname.contains('/'));
        }
    }

    // Invalid bundle format -> 400.
    let (bad_st, bad_val) = post_json(
        &app,
        &token,
        "/api/v1/documents/wlp4_bundle/export-bundle",
        json!({ "format": "tar_gz" }),
    )
    .await?;
    assert_eq!(bad_st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_val["code"], "INVALID_FORMAT");

    // 0 pages -> 400 EXPORT_INVALID_INPUT (seeded directly in repo since save_document blocks 0-page invalid docs with 422).
    let (app_empty, services_empty, token_empty, dir_empty) =
        setup_server_with_services("export_bundle_empty")?;
    let (st_empty, empty_created) = post_json(
        &app_empty,
        &token_empty,
        "/api/v1/documents/from-sample",
        json!({ "sample_id": "blank", "document_id": "wlp4_empty_pages", "title": "Empty" }),
    )
    .await?;
    assert_eq!(st_empty, StatusCode::OK);
    let mut empty_doc: p2a_schema::ArchitectureDocument =
        serde_json::from_value(empty_created["document"].clone())?;
    let rev = empty_doc.document_revision;
    empty_doc.document_revision = rev + 1;
    empty_doc.pages.clear();
    let (st_rejected, _) = post_json(
        &app_empty,
        &token_empty,
        "/api/v1/documents",
        json!({ "expected_document_revision": rev, "summary": "clear pages", "document": empty_doc }),
    )
    .await?;
    assert_eq!(st_rejected, StatusCode::UNPROCESSABLE_ENTITY);
    services_empty.seed_raw_document_for_test(Some(rev), &empty_doc, 1_700_000_000)?;
    let (lim_st, lim_val) = post_json(
        &app_empty,
        &token_empty,
        "/api/v1/documents/wlp4_empty_pages/export-bundle",
        json!({ "format": "svg_zip" }),
    )
    .await?;
    assert_eq!(lim_st, StatusCode::BAD_REQUEST);
    assert_eq!(lim_val["code"], "EXPORT_INVALID_INPUT");
    let _ = std::fs::remove_dir_all(&dir_empty);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn server_import_iac_preview_returns_layouts_and_degrades_gracefully(
) -> Result<(), Box<dyn std::error::Error>> {
    let (app, token, dir) = setup_server("iac_preview")?;

    // 1. Valid Terraform returns populated page_layouts.
    let (st_ok, ok_body) = post_json(
        &app,
        &token,
        "/api/v1/import/iac-preview",
        json!({
            "source_kind": "terraform",
            "source_id": "srv_valid",
            "content": "resource \"aws_vpc\" \"main\" { cidr_block = \"10.0.0.0/16\" }\nresource \"aws_lambda_function\" \"fn\" { function_name = \"fn\" }"
        }),
    )
    .await?;
    assert_eq!(st_ok, StatusCode::OK);
    assert_eq!(ok_body["requires_approval"], true);
    assert!(
        ok_body["page_layouts"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "expected non-empty page_layouts: {ok_body}"
    );
    assert!(ok_body["layout_unavailable_reason"].is_null());

    // 2. Validation-blocked TF still returns HTTP 200 with page_layouts: [] and layout_unavailable_reason.
    let (st_blk, blk_body) = post_json(
        &app,
        &token,
        "/api/v1/import/iac-preview",
        json!({
            "source_kind": "terraform",
            "source_id": "srv_blocked",
            "content": "resource \"aws_subnet\" \"orphan\" { cidr_block = \"10.0.1.0/24\" }"
        }),
    )
    .await?;
    assert_eq!(st_blk, StatusCode::OK);
    assert!(blk_body["validation"]["issues"]
        .as_array()
        .is_some_and(|issues| issues.iter().any(|i| i["severity"] == "error")));
    assert_eq!(
        blk_body["page_layouts"].as_array().map(|a| a.len()),
        Some(0)
    );
    assert!(blk_body["layout_unavailable_reason"].as_str().is_some());

    // 3. Oversized (> 2 MiB) returns 413 PREVIEW_SIZE_LIMIT_EXCEEDED.
    let huge = "x".repeat(MAX_IAC_PREVIEW_BYTES + 1);
    let (st_huge, huge_body) = post_json(
        &app,
        &token,
        "/api/v1/import/iac-preview",
        json!({
            "source_kind": "terraform",
            "source_id": "srv_huge",
            "content": huge
        }),
    )
    .await?;
    assert_eq!(st_huge, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(huge_body["code"], "PREVIEW_SIZE_LIMIT_EXCEEDED");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

fn png_ihdr_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

#[tokio::test]
async fn server_export_bundle_sanitizes_traversal_names_clamps_scale_and_enforces_32_page_cap(
) -> Result<(), Box<dyn std::error::Error>> {
    let (app, token, dir) = setup_server("export_bundle_adv")?;

    // 1. Seed a 4-page doc with path-traversal, leading-slash, spaces, and pure-Unicode page names.
    let (st_create, created) = post_json(
        &app,
        &token,
        "/api/v1/documents/from-sample",
        json!({
            "sample_id": "shorthand_single_page",
            "document_id": "wlp4_trav_doc",
            "title": "Traversal & Unicode Bundle"
        }),
    )
    .await?;
    assert_eq!(st_create, StatusCode::OK);
    let mut doc: p2a_schema::ArchitectureDocument =
        serde_json::from_value(created["document"].clone())?;
    let base_page = doc.pages[0].clone();
    let names = [
        ("p_trav", "../../etc/passwd"),
        ("p_abs", "/abs/path/to/secret"),
        ("p_uni", "  My Page 🚀 Name  "),
        ("p_emoji_only", "🚀🎉🔥"),
    ];
    doc.pages.clear();
    for (pid, pname) in names {
        let mut p = base_page.clone();
        p.id = pid.to_string();
        p.name = pname.to_string();
        doc.pages.push(p);
    }
    let rev = doc.document_revision;
    doc.document_revision = rev + 1;
    let (st_save, _) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": rev,
            "summary": "traversal page names",
            "document": doc,
            "approve_destructive": true
        }),
    )
    .await?;
    assert_eq!(st_save, StatusCode::OK);

    // SVG ZIP: verify sanitized filenames inside ZIP & manifest.json integrity.
    let svg_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wlp4_trav_doc/export-bundle")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(json!({ "format": "svg_zip" }).to_string()))?,
        )
        .await?;
    assert_eq!(svg_resp.status(), StatusCode::OK);
    let svg_zip = axum::body::to_bytes(svg_resp.into_body(), 16 * 1024 * 1024).await?;
    let mut svg_archive = ZipArchive::new(Cursor::new(svg_zip.to_vec()))?;
    assert_eq!(svg_archive.len(), 5);

    let mut manifest_raw = String::new();
    svg_archive
        .by_name("manifest.json")?
        .read_to_string(&mut manifest_raw)?;
    let manifest: Value = serde_json::from_str(&manifest_raw)?;
    assert_eq!(manifest["document_id"], "wlp4_trav_doc");
    let manifest_pages = manifest["pages"].as_array().ok_or("pages array")?;
    assert_eq!(manifest_pages.len(), 4);
    for (idx, (pid, pname)) in names.iter().enumerate() {
        let entry_meta = &manifest_pages[idx];
        assert_eq!(entry_meta["page_id"], *pid);
        assert_eq!(entry_meta["page_name"], *pname);
        let fname = entry_meta["filename"].as_str().ok_or("filename")?;
        assert!(!fname.contains(".."), "unsafe '..' in {fname}");
        assert!(!fname.starts_with('/'), "leading '/' in {fname}");
        assert!(!fname.contains('/'), "path separator '/' in {fname}");
        assert!(!fname.contains('\\'), "path separator '\\' in {fname}");
        assert!(fname.ends_with(".svg"));
        let mut entry = svg_archive.by_name(fname)?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        assert_eq!(
            entry_meta["byte_len"].as_u64(),
            Some(buf.len() as u64),
            "manifest byte_len mismatch for {fname}"
        );
    }
    // Pure emoji name falls back to sanitized page id ("p_emoji_only").
    assert_eq!(
        manifest_pages[3]["filename"].as_str(),
        Some("page-04-p_emoji_only.svg")
    );

    // 2. Scale clamping on png_zip: 0.0 and -5.0 clamp to 1.0; 99.0 clamps to 4.0.
    let mut dims_by_scale = std::collections::BTreeMap::new();
    for scale in [0.0_f64, -5.0, 1.0, 4.0, 99.0] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/documents/wlp4_trav_doc/export-bundle")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        json!({ "format": "png_zip", "scale": scale }).to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(resp.status(), StatusCode::OK, "scale {scale} failed");
        let zbytes = axum::body::to_bytes(resp.into_body(), 32 * 1024 * 1024).await?;
        let mut arch = ZipArchive::new(Cursor::new(zbytes.to_vec()))?;
        let mut png_bytes = Vec::new();
        arch.by_name("page-01-etc-passwd.png")?
            .read_to_end(&mut png_bytes)?;
        let dims = png_ihdr_dimensions(&png_bytes).ok_or("valid PNG IHDR")?;
        dims_by_scale.insert(scale.to_bits(), dims);
    }
    let dims_1 = dims_by_scale[&1.0_f64.to_bits()];
    let dims_4 = dims_by_scale[&4.0_f64.to_bits()];
    assert_eq!(dims_by_scale[&0.0_f64.to_bits()], dims_1);
    assert_eq!(dims_by_scale[&(-5.0_f64).to_bits()], dims_1);
    assert_eq!(dims_by_scale[&99.0_f64.to_bits()], dims_4);
    assert!(dims_4.0 > dims_1.0 && dims_4.1 > dims_1.1);

    // 3. Page limit boundary: 32 pages succeeds via HTTP+SQLite; 33 pages returns 413 EXPORT_LIMIT_EXCEEDED
    // when supplied to `export_bundle` (via repository returning 33 pages).
    seed_multipage_doc(&app, &token, "wlp4_32_pages", 32).await?;
    let resp_32 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wlp4_32_pages/export-bundle")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(json!({ "format": "svg_zip" }).to_string()))?,
        )
        .await?;
    assert_eq!(resp_32.status(), StatusCode::OK);
    let zip_32 = axum::body::to_bytes(resp_32.into_body(), 16 * 1024 * 1024).await?;
    assert_eq!(ZipArchive::new(Cursor::new(zip_32.to_vec()))?.len(), 33);

    // Build a 33-page doc from the 32-page doc and serve it through a DocumentRepository stub
    // to exercise `export_bundle_zip::MAX_BUNDLE_PAGES` (`413 EXPORT_LIMIT_EXCEEDED`).
    let container_33 = AppContainer::in_memory_with_workspace(&dir.join("repo33"))?;
    let base_services = container_33.services();
    let mut doc_33 = doc.clone();
    doc_33.meta.id = "wlp4_33_pages".to_string();
    doc_33.pages.clear();
    for idx in 1..=33 {
        let mut p = base_page.clone();
        p.id = format!("page_{idx}");
        p.name = format!("Page {idx}");
        doc_33.pages.push(p);
    }
    struct StaticDocRepo(p2a_schema::ArchitectureDocument);
    impl p2a_ports::DocumentRepository for StaticDocRepo {
        fn get_document(
            &self,
            id: &str,
        ) -> Result<Option<p2a_schema::ArchitectureDocument>, p2a_ports::PortError> {
            Ok((id == self.0.meta.id).then(|| self.0.clone()))
        }
        fn save_document(
            &self,
            _expected_revision: Option<u64>,
            _doc: &p2a_schema::ArchitectureDocument,
            _updated_at_epoch_secs: u64,
        ) -> Result<p2a_ports::DocumentSummary, p2a_ports::PortError> {
            Err(p2a_ports::PortError::not_supported("stub"))
        }
        fn commit_document_change_atomic(
            &self,
            _doc: &p2a_schema::ArchitectureDocument,
            _expected_rev: Option<u64>,
            _version_snapshot: Option<&p2a_ports::DocumentVersionRecord>,
            _audit_event: Option<&p2a_ports::AuditEventRecord>,
            _run_cas: Option<(&str, &str, &str, u64)>,
        ) -> Result<p2a_ports::DocumentSummary, p2a_ports::PortError> {
            Err(p2a_ports::PortError::not_supported("stub"))
        }
        fn list_documents(&self) -> Result<Vec<p2a_ports::DocumentSummary>, p2a_ports::PortError> {
            Ok(Vec::new())
        }
        fn delete_document(
            &self,
            _expected_revision: u64,
            _id: &str,
        ) -> Result<(), p2a_ports::PortError> {
            Err(p2a_ports::PortError::not_supported("stub"))
        }
        fn commit_document_change_with_cas_v6(
            &self,
            _doc: &p2a_schema::ArchitectureDocument,
            _expected_rev: Option<u64>,
            _version_snapshot: Option<&p2a_ports::DocumentVersionRecord>,
            _audit_event: Option<&p2a_ports::AuditEventRecord>,
            _run_cas: Option<p2a_ports::RunCasSpec<'_>>,
        ) -> Result<p2a_ports::DocumentSummary, p2a_ports::PortError> {
            Err(p2a_ports::PortError::not_supported("stub"))
        }
        fn delete_document_with_receipt_atomic(
            &self,
            _expected_revision: u64,
            _id: &str,
            _audit_event: &p2a_ports::AuditEventRecord,
            _run_cas: Option<p2a_ports::RunCasSpec<'_>>,
            _receipt: &p2a_ports::ProposalTerminalReceipt,
        ) -> Result<(), p2a_ports::PortError> {
            Err(p2a_ports::PortError::not_supported("stub"))
        }
        fn apply_history_cursor_transition_atomic(
            &self,
            _doc: &p2a_schema::ArchitectureDocument,
            _expected_rev: u64,
            _next_cursor: &p2a_ports::DocumentHistoryCursor,
            _audit_event: &p2a_ports::AuditEventRecord,
            _now_epoch_secs: u64,
        ) -> Result<p2a_ports::DocumentSummary, p2a_ports::PortError> {
            Err(p2a_ports::PortError::not_supported("stub"))
        }
    }
    let services_33 = std::sync::Arc::new(base_services.with_port_overrides(
        p2a_application::AppServicePortOverrides {
            docs: Some(std::sync::Arc::new(StaticDocRepo(doc_33))),
            ..Default::default()
        },
    ));
    let state_33 = ServerState::new(services_33, token.clone(), None);
    let app_33 = build_router(state_33);
    let (st_33, body_33) = post_json(
        &app_33,
        &token,
        "/api/v1/documents/wlp4_33_pages/export-bundle",
        json!({ "format": "svg_zip" }),
    )
    .await?;
    assert_eq!(st_33, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body_33["code"], "EXPORT_LIMIT_EXCEEDED");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn server_export_and_bundle_forward_aws_official_minimal_bw_and_dark_themes(
) -> Result<(), Box<dyn std::error::Error>> {
    use base64::Engine as _;

    let (app, token, dir) = setup_server("export_themes_u9")?;
    seed_multipage_doc(&app, &token, "u9_theme_doc", 2).await?;

    // 1. Single-page SVG export across all 3 theme presets.
    for (theme, expect_a, expect_b) in [
        ("aws_official", "fill=\"#FFFFFF\"", "stroke=\"#5A6572\""),
        ("minimal_bw", "fill=\"#FFFFFF\"", "stroke=\"#000000\""),
        ("dark", "fill=\"#16191F\"", "fill=\"#F2F4F7\""),
    ] {
        let (st, body) = post_json(
            &app,
            &token,
            "/api/v1/documents/u9_theme_doc/export",
            json!({ "format": "svg", "theme": theme }),
        )
        .await?;
        assert_eq!(st, StatusCode::OK, "svg export failed for {theme}: {body}");
        let svg = body["content"]["data"].as_str().ok_or("missing svg data")?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        assert!(
            svg.contains(expect_a) && svg.contains(expect_b),
            "svg for theme '{theme}' missing '{expect_a}' / '{expect_b}'"
        );
    }

    // 2. Single-page PNG export across all 3 theme presets produces distinct valid PNGs.
    let mut png_by_theme = std::collections::BTreeMap::new();
    for theme in ["aws_official", "minimal_bw", "dark"] {
        let (st, body) = post_json(
            &app,
            &token,
            "/api/v1/documents/u9_theme_doc/export",
            json!({ "format": "png", "theme": theme }),
        )
        .await?;
        assert_eq!(st, StatusCode::OK, "png export failed for {theme}: {body}");
        assert_eq!(body["content"]["encoding"], "base64");
        let b64 = body["content"]["data"]
            .as_str()
            .ok_or("missing png base64")?;
        let png_bytes = base64::engine::general_purpose::STANDARD.decode(b64)?;
        assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        png_by_theme.insert(theme, png_bytes);
    }
    assert_ne!(png_by_theme["aws_official"], png_by_theme["dark"]);
    assert_ne!(png_by_theme["minimal_bw"], png_by_theme["dark"]);
    assert_ne!(png_by_theme["aws_official"], png_by_theme["minimal_bw"]);

    // 3. Multi-page SVG ZIP & PNG ZIP bundles honor minimal_bw and dark themes.
    let mut png_zip_entries = std::collections::BTreeMap::new();
    for (theme, expect_a, expect_b) in [
        ("minimal_bw", "fill=\"#FFFFFF\"", "stroke=\"#000000\""),
        ("dark", "fill=\"#16191F\"", "fill=\"#F2F4F7\""),
    ] {
        let svg_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/documents/u9_theme_doc/export-bundle")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        json!({ "format": "svg_zip", "theme": theme }).to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(svg_resp.status(), StatusCode::OK);
        let svg_zip_bytes = axum::body::to_bytes(svg_resp.into_body(), 16 * 1024 * 1024).await?;
        let mut svg_arch = ZipArchive::new(Cursor::new(svg_zip_bytes.to_vec()))?;
        let mut page1_svg = String::new();
        svg_arch.by_index(0)?.read_to_string(&mut page1_svg)?;
        assert!(page1_svg.contains(expect_a) && page1_svg.contains(expect_b));

        let png_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/documents/u9_theme_doc/export-bundle")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        json!({ "format": "png_zip", "theme": theme }).to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(png_resp.status(), StatusCode::OK);
        let png_zip_bytes = axum::body::to_bytes(png_resp.into_body(), 16 * 1024 * 1024).await?;
        let mut png_arch = ZipArchive::new(Cursor::new(png_zip_bytes.to_vec()))?;
        let mut page1_png = Vec::new();
        png_arch.by_index(0)?.read_to_end(&mut page1_png)?;
        assert!(page1_png.starts_with(b"\x89PNG\r\n\x1a\n"));
        png_zip_entries.insert(theme, page1_png);
    }
    assert_ne!(png_zip_entries["minimal_bw"], png_zip_entries["dark"]);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

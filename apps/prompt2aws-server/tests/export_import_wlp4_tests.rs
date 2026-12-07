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

    // 0 pages -> 400 EXPORT_INVALID_INPUT.
    let (st_empty, empty_created) = post_json(
        &app,
        &token,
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
    let (st_saved, _) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({ "expected_document_revision": rev, "summary": "clear pages", "document": empty_doc }),
    )
    .await?;
    assert_eq!(st_saved, StatusCode::OK);
    let (lim_st, lim_val) = post_json(
        &app,
        &token,
        "/api/v1/documents/wlp4_empty_pages/export-bundle",
        json!({ "format": "svg_zip" }),
    )
    .await?;
    assert_eq!(lim_st, StatusCode::BAD_REQUEST);
    assert_eq!(lim_val["code"], "EXPORT_INVALID_INPUT");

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

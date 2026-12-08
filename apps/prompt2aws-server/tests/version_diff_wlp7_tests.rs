//! HTTP integration tests for `GET /api/v1/documents/{id}/versions/{vid}/diff` (`WLP-7`).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_application::AppServices;
use p2a_infrastructure::AppContainer;
use p2a_ports::{DocumentVersionSnapshot, DocumentVersionSummary, PortError, VersionRepository};
use p2a_schema::ArchitectureDocument;
use prompt2aws_server::{build_router, generate_session_token, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

struct CorruptingVersionRepo {
    inner: Arc<dyn VersionRepository>,
    corrupt_vid: String,
}

impl VersionRepository for CorruptingVersionRepo {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        self.inner.create_version(
            doc,
            parent_version_id,
            actor,
            summary,
            created_at_epoch_secs,
        )
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        self.inner.list_versions(document_id)
    }

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        if version_id == self.corrupt_vid {
            return Err(PortError::not_supported(
                "VERSION_SNAPSHOT_UNSUPPORTED: corrupt or unsupported snapshot",
            ));
        }
        self.inner.get_version_snapshot(document_id, version_id)
    }

    fn restore_version(
        &self,
        expected_revision: u64,
        document_id: &str,
        version_id: &str,
        actor: &str,
        now_epoch_secs: u64,
    ) -> Result<(ArchitectureDocument, DocumentVersionSummary), PortError> {
        self.inner.restore_version(
            expected_revision,
            document_id,
            version_id,
            actor,
            now_epoch_secs,
        )
    }
}

fn setup_server(
    tag: &str,
    corrupt_vid: Option<&str>,
) -> Result<(axum::Router, String, std::path::PathBuf), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_wlp7_srv_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let mut services = container.services();
    if let Some(vid) = corrupt_vid {
        let base = services;
        let wrapped_versions: Arc<dyn VersionRepository> = Arc::new(CorruptingVersionRepo {
            inner: Arc::clone(&base.versions),
            corrupt_vid: vid.to_string(),
        });
        services = Arc::new(AppServices {
            catalog: Arc::clone(&base.catalog),
            validator: Arc::clone(&base.validator),
            iac: Arc::clone(&base.iac),
            simulation: Arc::clone(&base.simulation),
            governance: base.governance,
            pricing: base.pricing,
            samples: Arc::clone(&base.samples),
            models: Arc::clone(&base.models),
            runtime_runs: Arc::clone(&base.runtime_runs),
            docs: Arc::clone(&base.docs),
            versions: wrapped_versions,
            audit: Arc::clone(&base.audit),
            chat_history: Arc::clone(&base.chat_history),
            policy: Arc::clone(&base.policy),
            approval_verifier: Arc::clone(&base.approval_verifier),
            cloud_discovery_factory: Arc::clone(&base.cloud_discovery_factory),
            aws_profiles: Arc::clone(&base.aws_profiles),
            workspace_iac: Arc::clone(&base.workspace_iac),
            workspace_lease: Arc::clone(&base.workspace_lease),
            cloud_pricing: base.cloud_pricing.clone(),
            secret_store: Arc::clone(&base.secret_store),
            entropy: Arc::clone(&base.entropy),
        });
    }
    let token = generate_session_token()?;
    let state = ServerState::new(services, token.clone(), None);
    Ok((build_router(state), token, dir))
}

async fn send_req(
    app: &axum::Router,
    method: &str,
    token: &str,
    uri: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:47831")
        .header("content-type", "application/json")
        .header("x-p2a-token", token);
    let req = match body {
        Some(v) => builder.body(Body::from(v.to_string()))?,
        None => builder.body(Body::empty())?,
    };
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024).await?;
    let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, val))
}

#[tokio::test]
async fn server_version_diff_returns_diff_and_layouts_and_422_on_corrupt_snapshot(
) -> Result<(), Box<dyn std::error::Error>> {
    let (app, token, dir) = setup_server("diff", Some("ver_corrupt"))?;

    let (st_create, created) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents/from-sample",
        Some(json!({
            "sample_id": "shorthand_single_page",
            "document_id": "wlp7_doc",
            "title": "WLP7 Base"
        })),
    )
    .await?;
    assert_eq!(st_create, StatusCode::OK);
    let ver0_id = created["version"]["version_id"]
        .as_str()
        .ok_or("missing version_id")?
        .to_string();

    let mut doc: ArchitectureDocument = serde_json::from_value(created["document"].clone())?;
    let rev = doc.document_revision;
    doc.document_revision = rev + 1;
    doc.pages[0].topology.nodes[0].label = "Modified Live Label".to_string();
    let (st_save, _) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({
            "expected_document_revision": rev,
            "summary": "Rename node",
            "document": doc
        })),
    )
    .await?;
    assert_eq!(st_save, StatusCode::OK);

    // 1. Valid diff route returns 200 with diff + page_layouts.
    let (st_diff, diff_body) = send_req(
        &app,
        "GET",
        &token,
        &format!("/api/v1/documents/wlp7_doc/versions/{ver0_id}/diff"),
        None,
    )
    .await?;
    assert_eq!(st_diff, StatusCode::OK);
    assert_eq!(diff_body["api_version"], "v1");
    assert_eq!(diff_body["document_id"], "wlp7_doc");
    assert_eq!(diff_body["live_revision"], 1);
    assert_eq!(diff_body["version_id"], ver0_id);
    assert_eq!(diff_body["version_revision"], 0);
    assert_eq!(diff_body["summary"]["updated_nodes"], 1);
    assert!(diff_body["summary"]["added_pages"].is_array());
    assert!(diff_body["summary"]["removed_pages"].is_array());
    assert!(diff_body["summary"]["updated_pages"].is_array());
    assert!(diff_body["snapshot_document"].is_object());
    assert!(diff_body["page_layouts"]
        .as_array()
        .is_some_and(|a| !a.is_empty()));
    assert!(diff_body["layout_unavailable_reason"].is_null());

    // 2. Corrupt/unsupported snapshot maps to 422 VERSION_SNAPSHOT_UNSUPPORTED (never 500!).
    let (st_corrupt, corrupt_body) = send_req(
        &app,
        "GET",
        &token,
        "/api/v1/documents/wlp7_doc/versions/ver_corrupt/diff",
        None,
    )
    .await?;
    assert_eq!(st_corrupt, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(corrupt_body["code"], "VERSION_SNAPSHOT_UNSUPPORTED");

    // 3. Missing / cross-document version returns 404.
    let (st_missing, _) = send_req(
        &app,
        "GET",
        &token,
        "/api/v1/documents/wlp7_doc/versions/ver_nonexistent/diff",
        None,
    )
    .await?;
    assert_eq!(st_missing, StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

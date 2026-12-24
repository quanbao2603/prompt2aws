//! HTTP integration tests for logical Undo/Redo over DB v7 `document_history_cursor` (`F-R17-06`).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_security::OsEntropySource;
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn setup_disk_server(
    dir: &std::path::Path,
) -> Result<(axum::Router, String), Box<dyn std::error::Error>> {
    let cfg = P2aConfig {
        workspace_dir: dir.to_path_buf(),
        db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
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
    Ok((build_router(state), token))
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
        Some(v) => builder.body(Body::from(serde_json::to_vec(&v)?))?,
        None => builder.body(Body::empty())?,
    };
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await?;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, json))
}

#[tokio::test]
async fn server_undo_redo_x3_branch_clear_restore_cas_and_reload(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_undo_redo_srv_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (app, token) = setup_disk_server(&dir)?;

    let mut doc: Value = serde_json::to_value(p2a_schema::parse_yaml(GOLDEN_AWS)?)?;
    doc["meta"]["id"] = json!("doc_srv_undo");
    doc["meta"]["title"] = json!("Title v1");
    doc["document_revision"] = json!(0);

    let (st1, r1) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({ "expected_document_revision": null, "summary": "v1", "document": doc })),
    )
    .await?;
    assert_eq!(st1, StatusCode::OK);
    let v1_id = r1["version"]["version_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let mut version_ids = vec![v1_id.clone()];
    for rev in 1..=3u64 {
        doc["document_revision"] = json!(rev);
        doc["meta"]["title"] = json!(format!("Title v{}", rev + 1));
        let (st, res) = send_req(
            &app,
            "POST",
            &token,
            "/api/v1/documents",
            Some(json!({
                "expected_document_revision": rev - 1,
                "summary": format!("v{}", rev + 1),
                "document": doc
            })),
        )
        .await?;
        assert_eq!(st, StatusCode::OK);
        version_ids.push(
            res["version"]["version_id"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        );
    }
    let (v2_id, v3_id, v4_id) = (&version_ids[1], &version_ids[2], &version_ids[3]);

    // GET /versions returns additive history_cursor
    let (st_list, list_res) = send_req(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_srv_undo/versions",
        None,
    )
    .await?;
    assert_eq!(st_list, StatusCode::OK);
    assert_eq!(list_res["history_cursor"]["current_version_id"], *v4_id);
    assert_eq!(list_res["history_cursor"]["can_undo"], true);
    assert_eq!(list_res["history_cursor"]["can_redo"], false);
    assert_eq!(list_res["history_cursor"]["redo_count"], 0);

    // Undo x3: v4 -> v3 -> v2 -> v1
    let (su1, u1) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents/doc_srv_undo/undo",
        Some(json!({ "expected_document_revision": 3 })),
    )
    .await?;
    assert_eq!(su1, StatusCode::OK);
    assert_eq!(u1["document"]["meta"]["title"], "Title v3");
    assert_eq!(u1["history_cursor"]["current_version_id"], *v3_id);
    assert_eq!(u1["history_cursor"]["redo_count"], 1);

    let (su2, u2) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents/doc_srv_undo/undo",
        Some(json!({ "expected_document_revision": 4 })),
    )
    .await?;
    assert_eq!(su2, StatusCode::OK);
    assert_eq!(u2["document"]["meta"]["title"], "Title v2");
    assert_eq!(u2["history_cursor"]["current_version_id"], *v2_id);
    assert_eq!(u2["history_cursor"]["redo_count"], 2);

    // Reload server from disk mid-undo to verify SQLite persistence!
    drop(app);
    let (app2, token2) = setup_disk_server(&dir)?;

    let (su3, u3) = send_req(
        &app2,
        "POST",
        &token2,
        "/api/v1/documents/doc_srv_undo/undo",
        Some(json!({ "expected_document_revision": 5 })),
    )
    .await?;
    assert_eq!(su3, StatusCode::OK);
    assert_eq!(u3["document"]["meta"]["title"], "Title v1");
    assert_eq!(u3["history_cursor"]["current_version_id"], v1_id);
    assert_eq!(u3["history_cursor"]["can_undo"], false);
    assert_eq!(u3["history_cursor"]["can_redo"], true);
    assert_eq!(u3["history_cursor"]["redo_count"], 3);

    // 4th undo fails with 409 APP_CANNOT_UNDO
    let (su4, u4) = send_req(
        &app2,
        "POST",
        &token2,
        "/api/v1/documents/doc_srv_undo/undo",
        Some(json!({ "expected_document_revision": 6 })),
    )
    .await?;
    assert_eq!(su4, StatusCode::CONFLICT);
    assert_eq!(u4["code"], "APP_CANNOT_UNDO");

    // CAS conflict returns 409
    let (scas, _) = send_req(
        &app2,
        "POST",
        &token2,
        "/api/v1/documents/doc_srv_undo/redo",
        Some(json!({ "expected_document_revision": 99 })),
    )
    .await?;
    assert_eq!(scas, StatusCode::CONFLICT);

    // Redo x3: v1 -> v2 -> v3 -> v4
    for (idx, (exp_rev, expected_title, expected_vid)) in [
        (6u64, "Title v2", v2_id.as_str()),
        (7u64, "Title v3", v3_id.as_str()),
        (8u64, "Title v4", v4_id.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        let (sr, rr) = send_req(
            &app2,
            "POST",
            &token2,
            "/api/v1/documents/doc_srv_undo/redo",
            Some(json!({ "expected_document_revision": exp_rev })),
        )
        .await?;
        assert_eq!(sr, StatusCode::OK);
        assert_eq!(rr["document"]["meta"]["title"], expected_title);
        assert_eq!(rr["history_cursor"]["current_version_id"], expected_vid);
        assert_eq!(rr["history_cursor"]["redo_count"], 2 - idx);
    }

    // Undo x2 -> v2, then save new edit -> clears linear redo while retaining v3 & v4
    let _ = send_req(
        &app2,
        "POST",
        &token2,
        "/api/v1/documents/doc_srv_undo/undo",
        Some(json!({ "expected_document_revision": 9 })),
    )
    .await?;
    let _ = send_req(
        &app2,
        "POST",
        &token2,
        "/api/v1/documents/doc_srv_undo/undo",
        Some(json!({ "expected_document_revision": 10 })),
    )
    .await?;
    doc["document_revision"] = json!(12);
    doc["meta"]["title"] = json!("Title v5");
    let (s5, r5) = send_req(
        &app2,
        "POST",
        &token2,
        "/api/v1/documents",
        Some(json!({ "expected_document_revision": 11, "summary": "v5", "document": doc })),
    )
    .await?;
    assert_eq!(s5, StatusCode::OK);
    let v5_id = r5["version"]["version_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let (_, list2) = send_req(
        &app2,
        "GET",
        &token2,
        "/api/v1/documents/doc_srv_undo/versions",
        None,
    )
    .await?;
    assert_eq!(list2["history_cursor"]["can_redo"], false);
    assert_eq!(list2["history_cursor"]["redo_count"], 0);
    assert!(list2["versions"]
        .as_array()
        .is_some_and(|arr| arr.len() == 5));

    // Restore v1 -> creates v6 whose parent is v5; Undo returns to Title v5!
    let (sres, _) = send_req(
        &app2,
        "POST",
        &token2,
        &format!("/api/v1/documents/doc_srv_undo/versions/{v1_id}/restore"),
        Some(json!({ "expected_document_revision": 12, "approved": true })),
    )
    .await?;
    assert_eq!(sres, StatusCode::OK);
    let (s_undo_res, u_res) = send_req(
        &app2,
        "POST",
        &token2,
        "/api/v1/documents/doc_srv_undo/undo",
        Some(json!({ "expected_document_revision": 13 })),
    )
    .await?;
    assert_eq!(s_undo_res, StatusCode::OK);
    assert_eq!(u_res["target_version_id"], v5_id);
    assert_eq!(u_res["document"]["meta"]["title"], "Title v5");

    drop(app2);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

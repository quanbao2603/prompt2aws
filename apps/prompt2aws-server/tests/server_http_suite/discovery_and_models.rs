use super::support::*;

#[tokio::test]
async fn server_discovery_targets_redaction_and_feature_gate() {
    let _lock = DISCOVERY_ENV_LOCK.lock().await;
    let tmp_dir = std::env::temp_dir().join(format!("p2a_srv_disc_env_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    assert!(std::fs::create_dir_all(&tmp_dir).is_ok());
    let cred_path = tmp_dir.join("dummy_creds.ini");
    let dummy_ak = "AKIAIOSFODNN7EXAMPLE";
    let dummy_sk = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
    let ini = format!(
        "[p2a-readonly]\naws_access_key_id = {dummy_ak}\naws_secret_access_key = {dummy_sk}\n\n[sandbox]\naws_access_key_id = AKIA1111111111111111\naws_secret_access_key = dummy-secret-two\n"
    );
    assert!(std::fs::write(&cred_path, ini).is_ok());

    let (app, token) = make_test_app();
    let cred_path_str = cred_path.to_string_lossy().to_string();

    let body_text = {
        let _env = ServerEnvGuard::set("AWS_SHARED_CREDENTIALS_FILE", cred_path.as_os_str());
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/discovery/targets")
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
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        String::from_utf8_lossy(&bytes).to_string()
    };

    assert!(!body_text.contains(dummy_ak));
    assert!(!body_text.contains(dummy_sk));
    assert!(!body_text.contains("dummy-secret-two"));
    assert!(!body_text.contains(&cred_path_str));
    let json: serde_json::Value = serde_json::from_str(&body_text)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(json["api_version"], "v1");
    assert_eq!(json["credential_source"], "shared_credentials_file");
    assert_eq!(json["redacted_status"], "ok");
    assert_eq!(
        json["aws_profiles"],
        serde_json::json!(["p2a-readonly", "sandbox"])
    );
    #[cfg(feature = "aws-live")]
    assert_eq!(json["aws_sso_available"], true);
    #[cfg(not(feature = "aws-live"))]
    assert_eq!(json["aws_sso_available"], false);

    // Partial manual credentials must be rejected with 400 INVALID_CREDENTIALS.
    let partial_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/discovery/preview")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "target": "aws-live", "region": "us-east-1", "access_key_id": "AKIAIOSFODNN7EXAMPLE" })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(partial_resp.status(), StatusCode::BAD_REQUEST);
    let partial_bytes = axum::body::to_bytes(partial_resp.into_body(), 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let partial_json: serde_json::Value = serde_json::from_slice(&partial_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(partial_json["code"], "INVALID_CREDENTIALS");

    let aws_target = json["targets"]
        .as_array()
        .and_then(|arr| arr.iter().find(|t| t["target"] == "aws-live"))
        .cloned()
        .unwrap_or_else(|| unreachable!());
    if cfg!(feature = "aws-live") {
        assert_eq!(aws_target["available"], true);
    } else {
        assert_eq!(aws_target["available"], false);
        assert!(aws_target["unavailable_reason"]
            .as_str()
            .unwrap_or_default()
            .contains("aws-live"));

        let live_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/discovery/preview")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({ "target": "aws", "profile": "p2a-readonly" })
                            .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(live_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let err_bytes = axum::body::to_bytes(live_resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let err_json: serde_json::Value = serde_json::from_slice(&err_bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err_json["code"], "NOT_CONFIGURED");
        assert!(err_json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("aws-live"));
    }

    // Directory credentials path -> redacted_status == "is_directory" without leaking path
    let dir_json = {
        let _env = ServerEnvGuard::set("AWS_SHARED_CREDENTIALS_FILE", tmp_dir.as_os_str());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/discovery/targets")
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
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let txt = String::from_utf8_lossy(&bytes).to_string();
        assert!(!txt.contains(&tmp_dir.to_string_lossy().to_string()));
        serde_json::from_str::<serde_json::Value>(&txt)
            .ok()
            .unwrap_or_else(|| unreachable!())
    };
    assert_eq!(dir_json["redacted_status"], "is_directory");
    assert_eq!(dir_json["aws_profiles"], serde_json::json!([]));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn server_discovery_preview_validates_profile_loopback_and_never_commits() {
    let (app, token) = make_test_app();

    // Invalid profiles -> 400 INVALID_PROFILE
    for bad_profile in ["../etc/passwd", "bad profile", "", "a/b"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/discovery/preview")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({ "target": "mock", "profile": bad_profile }).to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let err_json: serde_json::Value = serde_json::from_slice(&bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err_json["code"], "INVALID_PROFILE");
    }

    // Non-loopback ministack_endpoint -> 403 POLICY_DENIED; malformed URL -> 400 INVALID_URL
    for (bad_url, expected_status, expected_code) in [
        (
            "http://169.254.169.254/latest/meta-data",
            StatusCode::FORBIDDEN,
            "POLICY_DENIED",
        ),
        (
            "https://evil.example.com:4566",
            StatusCode::FORBIDDEN,
            "POLICY_DENIED",
        ),
        ("not-a-url", StatusCode::BAD_REQUEST, "INVALID_URL"),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/discovery/preview")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "target": "ministack",
                            "ministack_endpoint": bad_url
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(resp.status(), expected_status);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let err_json: serde_json::Value = serde_json::from_slice(&bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err_json["code"], expected_code);
    }

    // Valid mock preview returns scan_id, truncated_at_limit, capabilities_snapshot, requires_approval=true and NEVER commits
    let ok_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/discovery/preview")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "target": "mock",
                        "region": "us-west-2",
                        "profile": "p2a-readonly",
                        "requested_services": ["ec2", "s3"],
                        "document_id": "disc_preview_no_commit"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let ok_bytes = axum::body::to_bytes(ok_resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let ok_json: serde_json::Value = serde_json::from_slice(&ok_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_json["requires_approval"], true);
    assert_eq!(ok_json["truncated_at_limit"], false);
    assert!(!ok_json["scan_id"].as_str().unwrap_or_default().is_empty());
    assert!(ok_json["capabilities_snapshot"].is_object());

    let get_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/disc_preview_no_commit")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn server_persistent_models_storage_mode_clear_api_key_and_restart_persistence() {
    let dir = std::env::temp_dir().join(format!("p2a_srv_wl2_models_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let db_path = dir.join("models_persist.sqlite");
    let secret_val = "sk-wl2-server-secret-never-serialized-98765";

    let cfg = p2a_infrastructure::P2aConfig {
        workspace_dir: dir.clone(),
        db_path: db_path.clone(),
        ..Default::default()
    };
    let make_container_cfg = || AppContainerConfig {
        config: cfg.clone(),
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    };

    // Session 1: save custom profile -> storage_mode == "memory", has_api_key == true, update preserves key, clear_api_key clears it
    {
        let container = AppContainer::build(make_container_cfg())
            .ok()
            .unwrap_or_else(|| unreachable!());
        let token = fresh_token();
        let state = ServerState::new(container.services(), token.clone(), None);
        let app = build_router(state);

        let save_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "persist_openai",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "gpt-4o-mini",
                            "api_key": secret_val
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
        let save_bytes = axum::body::to_bytes(save_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let save_text = String::from_utf8_lossy(&save_bytes).to_string();
        assert!(!save_text.contains(secret_val));
        let save_json: serde_json::Value = serde_json::from_str(&save_text)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(save_json["model"]["has_api_key"], true);
        assert_eq!(save_json["model"]["storage_mode"], "memory");

        // Reject invalid reasoning_effort & out-of-range max_output_tokens with HTTP 400
        let bad_eff_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "bad_eff_prof",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "o3-mini",
                            "reasoning_effort": "ultra"
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(bad_eff_resp.status(), StatusCode::BAD_REQUEST);

        let bad_tok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "bad_tok_prof",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "o3-mini",
                            "max_output_tokens": 128
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(bad_tok_resp.status(), StatusCode::BAD_REQUEST);

        // Update model_id + reasoning_effort + max_output_tokens without sending api_key -> preserves existing key
        let upd_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "persist_openai",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "gpt-4.1",
                            "reasoning_effort": "low",
                            "max_output_tokens": 16384
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(upd_resp.status(), StatusCode::OK);
        let upd_bytes = axum::body::to_bytes(upd_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let upd_json: serde_json::Value = serde_json::from_slice(&upd_bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(upd_json["model"]["has_api_key"], true);
        assert_eq!(upd_json["model"]["model_id"], "gpt-4.1");
        assert_eq!(upd_json["model"]["reasoning_effort"], "low");
        assert_eq!(upd_json["model"]["max_output_tokens"], 16384);

        // Clear API key -> has_api_key == false, metadata & reasoning controls preserved
        let clr_resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "persist_openai",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "gpt-4.1",
                            "clear_api_key": true,
                            "reasoning_effort": "low",
                            "max_output_tokens": 16384
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(clr_resp.status(), StatusCode::OK);
        let clr_bytes = axum::body::to_bytes(clr_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let clr_json: serde_json::Value = serde_json::from_slice(&clr_bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(clr_json["model"]["has_api_key"], false);
        assert_eq!(clr_json["model"]["reasoning_effort"], "low");
        assert_eq!(clr_json["model"]["max_output_tokens"], 16384);
    }

    // Session 2: rebuild AppContainer against same SQLite DB -> metadata persists cleanly with zero secrets
    {
        let container2 = AppContainer::build(make_container_cfg())
            .ok()
            .unwrap_or_else(|| unreachable!());
        let token2 = fresh_token();
        let state2 = ServerState::new(container2.services(), token2.clone(), None);
        let app2 = build_router(state2);

        let list_resp = app2
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token2)
                    .body(Body::empty())
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_bytes = axum::body::to_bytes(list_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let list_text = String::from_utf8_lossy(&list_bytes).to_string();
        assert!(!list_text.contains(secret_val));
        let list_json: serde_json::Value = serde_json::from_str(&list_text)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(list_json["models"][0]["id"], "persist_openai");
        assert_eq!(list_json["models"][0]["model_id"], "gpt-4.1");
        assert_eq!(list_json["models"][0]["storage_mode"], "memory");
        assert_eq!(list_json["models"][0]["has_api_key"], false);
        assert_eq!(list_json["models"][0]["reasoning_effort"], "low");
        assert_eq!(list_json["models"][0]["max_output_tokens"], 16384);

        // Reset reasoning_effort back to "auto" and max_output_tokens to null
        let reset_resp = app2
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token2)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "persist_openai",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "gpt-4.1",
                            "reasoning_effort": "auto",
                            "max_output_tokens": null
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(reset_resp.status(), StatusCode::OK);
        let reset_bytes = axum::body::to_bytes(reset_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let reset_json: serde_json::Value = serde_json::from_slice(&reset_bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(reset_json["model"].get("reasoning_effort").is_none());
        assert!(reset_json["model"].get("max_output_tokens").is_none());

        let del_resp = app2
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/session/models/persist_openai")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token2)
                    .body(Body::empty())
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(del_resp.status(), StatusCode::OK);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

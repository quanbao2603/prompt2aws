//! Offline server HTTP tests for `/api/v1/system/update/*` (`v0.2.0`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use p2a_ports::{
    CancellationCheck, PortError, ReleaseApplyRequest, ReleaseApplyResult, ReleaseCheckRequest,
    ReleaseCheckResult, ReleaseRollbackResult, ReleaseUpdatePort, OFFICIAL_RELEASE_REPO,
};
use prompt2aws_server::ServerState;
use serde_json::json;
use tower::ServiceExt as _;

use super::support::{
    build_router, make_test_app, AppContainer, AppContainerConfig, Body, Request, StatusCode,
};

#[derive(Debug)]
struct MockReleasePort {
    restart_flag: Arc<AtomicBool>,
}

impl MockReleasePort {
    fn ok_check(&self) -> ReleaseCheckResult {
        ReleaseCheckResult {
            current_version: "0.1.0".to_string(),
            latest_version: Some("v0.2.0".to_string()),
            update_available: true,
            disabled: false,
            offline: false,
            can_self_update: true,
            rollback_available: false,
            repo: OFFICIAL_RELEASE_REPO.to_string(),
            target: "x86_64-pc-windows-msvc".to_string(),
            install_dir: Some("C:\\test".to_string()),
            release_url: Some(
                "https://github.com/quanbao2603/prompt2aws/releases/tag/v0.2.0".to_string(),
            ),
            release_notes: Some("Update notes".to_string()),
            published_at: None,
            checked_at_epoch_secs: 1_700_000_000,
            status_message: "New version v0.2.0 available".to_string(),
        }
    }
}

impl ReleaseUpdatePort for MockReleasePort {
    fn check_latest(
        &self,
        _req: &ReleaseCheckRequest,
        _cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseCheckResult, PortError> {
        Ok(self.ok_check())
    }

    fn apply_update(
        &self,
        _req: &ReleaseApplyRequest,
        _cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseApplyResult, PortError> {
        self.restart_flag.store(true, Ordering::SeqCst);
        Ok(ReleaseApplyResult {
            previous_version: "0.1.0".to_string(),
            installed_version: "v0.2.0".to_string(),
            target: "x86_64-pc-windows-msvc".to_string(),
            install_dir: "C:\\test".to_string(),
            sha256: "a".repeat(64),
            updated_binaries: vec!["prompt2aws-server.exe".to_string()],
            rollback_available: true,
            restart_recommended: true,
        })
    }

    fn rollback_update(&self) -> Result<ReleaseRollbackResult, PortError> {
        Ok(ReleaseRollbackResult {
            restored_binaries: vec!["prompt2aws-server.exe".to_string()],
            install_dir: "C:\\test".to_string(),
            restart_recommended: true,
        })
    }
}

#[tokio::test]
async fn system_update_routes_require_web_token_and_enforce_official_repo_and_restart(
) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Auth guard: unauthenticated GET /api/v1/system/update/check is rejected (401).
    let (router, token) = make_test_app();
    let unauth = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/system/update/check")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Authenticated check with mock ReleaseUpdatePort + POST apply triggers graceful restart.
    let dir = std::env::temp_dir().join(format!("p2a_upd_srv_{}", std::process::id()));
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let restart_flag = Arc::new(AtomicBool::new(false));
    let mock_port: Arc<dyn ReleaseUpdatePort> = Arc::new(MockReleasePort {
        restart_flag: Arc::clone(&restart_flag),
    });
    let services = Arc::new(container.services().with_port_overrides(
        p2a_application::AppServicePortOverrides {
            release_update: Some(Some(mock_port)),
            ..Default::default()
        },
    ));
    let state = ServerState::build(services, token.clone(), None);
    let app_facade = state.app.clone();
    let restart_notify = app_facade.restart_notify();
    let app = build_router(state);

    let ok_check = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/system/update/check")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(ok_check.status(), StatusCode::OK);
    let body_bytes = axum::body::to_bytes(ok_check.into_body(), 65536).await?;
    let check_json: serde_json::Value = serde_json::from_slice(&body_bytes)?;
    assert_eq!(check_json["result"]["update_available"], true);

    // POST apply with repo_override is rejected (official repo strictly enforced).
    let reject_override = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/system/update/apply")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "repo_override": "attacker/evil", "restart": false }).to_string(),
                ))?,
        )
        .await?;
    assert!(
        reject_override.status() == StatusCode::FORBIDDEN
            || reject_override.status() == StatusCode::PRECONDITION_REQUIRED
    );

    // POST apply with restart: true succeeds and schedules graceful restart.
    let ok_apply = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/system/update/apply")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "restart": true }).to_string()))?,
        )
        .await?;
    assert_eq!(ok_apply.status(), StatusCode::OK);
    assert!(restart_flag.load(Ordering::SeqCst));
    restart_notify.notified().await;
    assert!(app_facade.is_restart_requested());
    // Ensure unused import warning for AppContainerConfig does not occur.
    let _ = AppContainerConfig::in_memory(dir);
    Ok(())
}

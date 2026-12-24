//! Integration tests for Milestone R17-C2 (`F-R17-10`):
//! 1. Session token near-expiry CSPRNG rotation (`X-P2A-Session-Rotated`), 300s grace period,
//!    `POST /api/v1/session/refresh`, bootstrap reload recovery, and hard `401` after grace.
//! 2. `CancelOnDrop` cancellation wiring into `catalog_sync_handler` -> `sync_official_icons`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_application::{AppServicePortOverrides, CatalogService, MetadataOnlyIconResolver};
use p2a_catalog::CatalogRegistry;
use p2a_infrastructure::AppContainer;
use p2a_ports::{
    CancellationCheck, CatalogRemoteSyncer, CatalogSyncResult, FixedClock, PortError,
    PortErrorCategory,
};
use p2a_security::OsEntropySource;
use prompt2aws_server::state::{ROTATED_TOKEN_GRACE_SECS, ROTATE_WINDOW_SECS};
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use tokio::sync::Notify;
use tower::ServiceExt as _;

const FIXED_NOW: u64 = 1_750_000_000;

fn fresh_token() -> String {
    generate_session_token_with(&OsEntropySource)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

#[tokio::test]
async fn server_rotates_near_expiry_token_serves_grace_and_exposes_rotated_header(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_r17c2_rotate_{}", std::process::id()));
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let token1 = fresh_token();
    let state = ServerState::with_clock(
        container.services(),
        token1.clone(),
        None,
        Arc::new(FixedClock::new(0, FIXED_NOW)),
    );
    let app = build_router(Arc::clone(&state));

    // Put token2 inside `ROTATE_WINDOW_SECS` before expiry while expiring token1's prior slot.
    let now = FIXED_NOW;
    let token2 = fresh_token();
    let near_ttl = ROTATE_WINDOW_SECS.max(120);
    state
        .session_auth
        .rotate_session_token_at(token2.clone(), near_ttl, now.saturating_sub(600));

    // 1. Authenticated request with near-expiry token2 triggers CSPRNG rotation and returns `X-P2A-Session-Rotated`.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("origin", "http://127.0.0.1:47831")
                .header("x-p2a-token", &token2)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(resp.status(), StatusCode::OK);
    let expose = resp
        .headers()
        .get("access-control-expose-headers")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(
        expose
            .to_ascii_lowercase()
            .contains("x-p2a-session-rotated"),
        "expected X-P2A-Session-Rotated in Access-Control-Expose-Headers, got '{expose}'"
    );
    let token3 = resp
        .headers()
        .get("x-p2a-session-rotated")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert_eq!(token3.len(), 64, "rotated token must be 256-bit hex");
    assert_ne!(token3, token2);

    // 2. Old token2 remains valid during the 300s grace period AND returns the active token3 in header.
    let grace_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token2)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(grace_resp.status(), StatusCode::OK);
    assert_eq!(
        grace_resp
            .headers()
            .get("x-p2a-session-rotated")
            .and_then(|v| v.to_str().ok()),
        Some(token3.as_str())
    );

    // 3. Bootstrap HTML (`GET /`) serves the rotated active token3 on page reload.
    let boot = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(boot.status(), StatusCode::OK);
    let html = String::from_utf8_lossy(&axum::body::to_bytes(boot.into_body(), 256 * 1024).await?)
        .to_string();
    assert!(html.contains(&token3));
    assert!(!html.contains(&token2));

    // 4. After grace window (300s) expires, token2 is hard-rejected while token3 stays valid.
    assert_eq!(ROTATED_TOKEN_GRACE_SECS, 300);
    assert!(state
        .session_auth
        .verify_session_token(&token2, now + ROTATED_TOKEN_GRACE_SECS - 1));
    assert!(!state
        .session_auth
        .verify_session_token(&token2, now + ROTATED_TOKEN_GRACE_SECS));
    assert!(state
        .session_auth
        .verify_session_token(&token3, now + ROTATED_TOKEN_GRACE_SECS));

    // Simulate expired grace on HTTP layer by rotating with a past timestamp so token2's grace has elapsed.
    let token4 = fresh_token();
    state.session_auth.rotate_session_token_at(
        token4.clone(),
        3600,
        now.saturating_sub(ROTATED_TOKEN_GRACE_SECS + 10),
    );
    let post_grace = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token2)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(post_grace.status(), StatusCode::UNAUTHORIZED);

    let ok_new = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token4)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(ok_new.status(), StatusCode::OK);

    Ok(())
}

#[tokio::test]
async fn session_refresh_endpoint_rotates_token_and_bootstrap_recovers_expired_session(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_r17c2_refresh_{}", std::process::id()));
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let token1 = fresh_token();
    let state = ServerState::with_clock(
        container.services(),
        token1.clone(),
        None,
        Arc::new(FixedClock::new(0, FIXED_NOW)),
    );
    let app = build_router(Arc::clone(&state));

    // 1. Foreign Host is blocked (403); missing token is blocked (401).
    let bad_host = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/refresh")
                .header("host", "evil.example.com")
                .header("x-p2a-token", &token1)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bad_host.status(), StatusCode::FORBIDDEN);

    let no_tok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/refresh")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(no_tok.status(), StatusCode::UNAUTHORIZED);

    // 2. Valid POST /api/v1/session/refresh returns { api_token, expires_at_unix } + X-P2A-Session-Rotated.
    let refresh_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/refresh")
                .header("host", "127.0.0.1:47831")
                .header("origin", "http://127.0.0.1:47831")
                .header("x-p2a-token", &token1)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(refresh_resp.status(), StatusCode::OK);
    let hdr_tok = refresh_resp
        .headers()
        .get("x-p2a-session-rotated")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body_bytes = axum::body::to_bytes(refresh_resp.into_body(), 64 * 1024).await?;
    let body_json: serde_json::Value = serde_json::from_slice(&body_bytes)?;
    let api_token = body_json["api_token"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let expires_at = body_json["expires_at_unix"].as_u64().unwrap_or(0);
    assert_eq!(api_token.len(), 64);
    assert_ne!(api_token, token1);
    assert_eq!(hdr_tok, api_token);
    assert!(expires_at > FIXED_NOW);

    // 3. Hard expiry rejects /api/v1/session/refresh with 401 SECURITY_TOKEN_INVALID,
    //    and page reload (`GET /`) rotates to a fresh active token.
    state.session_auth.expire_session_token_now();
    let expired_refresh = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/refresh")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &api_token)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(expired_refresh.status(), StatusCode::UNAUTHORIZED);
    let err_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(expired_refresh.into_body(), 64 * 1024).await?,
    )?;
    assert_eq!(err_json["code"], "SECURITY_TOKEN_INVALID");

    let reload_boot = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(reload_boot.status(), StatusCode::OK);
    let fresh_after_reload = state.session_auth.active_session_token();
    assert_ne!(fresh_after_reload, api_token);
    let health_after_reload = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &fresh_after_reload)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(health_after_reload.status(), StatusCode::OK);

    Ok(())
}

struct BlockingCancelSyncPort {
    entered: Arc<Notify>,
    observed_cancelled: Arc<AtomicBool>,
    done: Arc<Notify>,
}

impl CatalogRemoteSyncer for BlockingCancelSyncPort {
    fn sync_official_aws_icons(
        &self,
        cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncResult, PortError> {
        self.entered.notify_one();
        let (lock, cv) = (std::sync::Mutex::new(()), std::sync::Condvar::new());
        for _ in 0..500 {
            if cancel.is_cancelled() {
                self.observed_cancelled.store(true, Ordering::SeqCst);
                self.done.notify_one();
                return Err(PortError::cancelled());
            }
            let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            let _ = cv.wait_timeout(guard, Duration::from_millis(5));
        }
        self.done.notify_one();
        Err(PortError::new(
            "TEST_TIMEOUT",
            PortErrorCategory::Network,
            "timed out waiting for cancel",
            true,
        ))
    }
}

#[tokio::test]
async fn dropping_in_flight_catalog_sync_future_sets_atomic_cancel_flag(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_r17c2_cancel_sync_{}", std::process::id()));
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let entered = Arc::new(Notify::new());
    let observed_cancelled = Arc::new(AtomicBool::new(false));
    let done = Arc::new(Notify::new());

    let mock_sync = Arc::new(BlockingCancelSyncPort {
        entered: Arc::clone(&entered),
        observed_cancelled: Arc::clone(&observed_cancelled),
        done: Arc::clone(&done),
    });
    let catalog_svc = Arc::new(CatalogService::new(
        Arc::new(CatalogRegistry::from_embedded()?),
        None,
        Some(mock_sync),
        Arc::new(MetadataOnlyIconResolver),
    ));
    let services = Arc::new(
        container
            .services()
            .with_port_overrides(AppServicePortOverrides {
                catalog: Some(catalog_svc),
                ..Default::default()
            }),
    );

    let token = fresh_token();
    let state = ServerState::new(services, token.clone(), None);
    let app = build_router(state);

    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/catalog/sync")
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .body(Body::empty())?;

    let handle = tokio::spawn(async move { app.oneshot(req).await });
    tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;

    // Abort / drop the in-flight HTTP request future (simulating client disconnect).
    handle.abort();
    let _ = handle.await;

    // Blocking worker inside `sync_official_icons` MUST observe `AtomicCancelFlag` becoming `true`.
    tokio::time::timeout(Duration::from_secs(2), done.notified()).await?;
    assert!(
        observed_cancelled.load(Ordering::SeqCst),
        "CancelOnDrop must set AtomicCancelFlag inside CatalogService::sync_official_icons"
    );

    Ok(())
}

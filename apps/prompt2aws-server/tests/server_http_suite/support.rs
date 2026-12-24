//! Integration tests for `prompt2aws-server` security middleware, CAS concurrency,
//! layout patching, AI preview/commit, version restore, and export (`phase-5` §3 5C).

pub(super) use std::sync::Arc;

pub(super) use axum::body::Body;
pub(super) use axum::http::{HeaderValue, Request, StatusCode};
pub(super) use p2a_infrastructure::{AppContainer, AppContainerConfig};
pub(super) use p2a_ports::{ApprovalActor, ApprovalToken};
pub(super) use p2a_schema::{fingerprint_full, fingerprint_topology, parse_yaml};
pub(super) use p2a_security::{OsEntropySource, OutboundNetPolicy};
pub(super) use prompt2aws_server::state::ROTATED_TOKEN_GRACE_SECS;
pub(super) use prompt2aws_server::{
    build_router, generate_session_token_with, is_allowed_host, is_allowed_origin, ServerState,
};
pub(super) use tower::ServiceExt as _;

pub(super) const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

pub(super) fn fresh_token() -> String {
    generate_session_token_with(&OsEntropySource)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

pub(super) async fn read_http_request_full(sock: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt as _;

    const MAX_REQ_BYTES: usize = 256 * 1024;
    let mut req_buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;
    loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        let room = MAX_REQ_BYTES.saturating_sub(req_buf.len());
        req_buf.extend_from_slice(&tmp[..n.min(room)]);
        if header_end.is_none() {
            if let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let hdr_str = String::from_utf8_lossy(&req_buf[..pos]);
                for line in hdr_str.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse::<usize>().unwrap_or(0);
                        }
                    }
                }
                header_end = Some(pos + 4);
            }
        }
        if let Some(he) = header_end {
            if req_buf.len() >= he.saturating_add(content_len) || req_buf.len() >= MAX_REQ_BYTES {
                break;
            }
        } else if req_buf.len() >= MAX_REQ_BYTES {
            break;
        }
    }
    String::from_utf8_lossy(&req_buf).to_string()
}

pub(super) async fn write_http_response_close(
    sock: &mut tokio::net::TcpStream,
    status_line: &str,
    extra_headers: &str,
    body: &str,
) {
    use tokio::io::AsyncWriteExt as _;

    let resp = format!(
        "HTTP/1.1 {status_line}\r\n{extra_headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len(),
    );
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.flush().await;
    let _ = sock.shutdown().await;
}

pub(super) fn make_test_app() -> (axum::Router, String) {
    let dir = std::env::temp_dir().join("p2a_server_int_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    (build_router(state), token)
}
pub(super) static DISCOVERY_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) struct ServerEnvGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl ServerEnvGuard {
    pub(super) fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
        let prev = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, prev }
    }
}

impl Drop for ServerEnvGuard {
    fn drop(&mut self) {
        match self.prev.take() {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

pub(super) fn unique_server_temp_dir(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("p2a_srv_{tag}_{}_{id}", std::process::id()))
}

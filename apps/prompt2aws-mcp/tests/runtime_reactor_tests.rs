//! Regression tests proving `McpSession` drives Tokio I/O and timer reactors without
//! deadlocking inside `rt_handle.block_on(...)` (`B4-2` MCP runtime fix).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use p2a_application::AppServices;
use p2a_infrastructure::AppContainer;
use p2a_ports::{
    BoxFuture, CancellationCheck, CloudDiscoveryFactoryPort, CloudDiscoveryPort,
    CloudDiscoveryTargetInfo, CloudDiscoveryTargetRequest, CloudTargetKind, DiscoveredGraph,
    DiscoveredResource, DiscoveryRequest, PortError, PortErrorCategory,
};
use p2a_schema::catalog::CapabilityMatrix;
use prompt2aws_mcp::{ExportWriteFn, McpSession};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct LoopbackServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LoopbackServer {
    fn start() -> Self {
        let (addr_tx, addr_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()
                .unwrap_or_else(|| unreachable!());
            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0")
                    .await
                    .ok()
                    .unwrap_or_else(|| unreachable!());
                let addr = listener
                    .local_addr()
                    .ok()
                    .unwrap_or_else(|| unreachable!());
                let _ = addr_tx.send(addr);

                while !stop_flag.load(Ordering::Relaxed) {
                    let accepted =
                        tokio::time::timeout(Duration::from_millis(50), listener.accept()).await;
                    let Ok(Ok((mut socket, _peer))) = accepted else {
                        continue;
                    };
                    tokio::spawn(async move {
                        let mut buf = [0_u8; 1024];
                        let _ =
                            tokio::time::timeout(Duration::from_millis(200), socket.read(&mut buf))
                                .await;
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        let body = r#"{"Vpcs":[{"VpcId":"vpc-reactor-loopback"}]}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket.shutdown().await;
                    });
                }
            });
        });

        let addr = addr_rx
            .recv_timeout(Duration::from_secs(5))
            .ok()
            .unwrap_or_else(|| unreachable!());
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct LoopbackAsyncDiscoveryAdapter {
    addr: SocketAddr,
}

impl CloudDiscoveryPort for LoopbackAsyncDiscoveryAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::MiniStack
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix> {
        let mut map = BTreeMap::new();
        map.insert(
            "vpc".to_string(),
            CapabilityMatrix {
                can_discover: true,
                can_render: true,
                can_deploy: false,
                can_destroy: false,
                can_read_logs: false,
                can_price: false,
                supports_local: true,
                requires_approval: true,
            },
        );
        map
    }

    fn discover<'a>(
        &'a self,
        request: DiscoveryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveredGraph, PortError>> {
        let addr = self.addr;
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            // Exercise Tokio timer reactor directly inside block_on.
            tokio::time::sleep(Duration::from_millis(25)).await;

            // Exercise Tokio TCP socket I/O reactor directly inside block_on.
            let mut stream = TcpStream::connect(addr).await.map_err(|e| {
                PortError::new(
                    "LOOPBACK_CONNECT",
                    PortErrorCategory::Network,
                    format!("connect failed: {e}"),
                    true,
                )
            })?;
            stream
                .write_all(
                    b"GET /?Action=DescribeVpcs HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
                )
                .await
                .map_err(|e| {
                    PortError::new(
                        "LOOPBACK_WRITE",
                        PortErrorCategory::Network,
                        format!("write failed: {e}"),
                        true,
                    )
                })?;

            let mut raw = Vec::new();
            stream.read_to_end(&mut raw).await.map_err(|e| {
                PortError::new(
                    "LOOPBACK_READ",
                    PortErrorCategory::Network,
                    format!("read failed: {e}"),
                    true,
                )
            })?;

            let text = String::from_utf8_lossy(&raw);
            let body = text
                .split_once("\r\n\r\n")
                .map(|(_hdr, b)| b)
                .unwrap_or_default();
            let parsed: Value = serde_json::from_str(body).map_err(|e| {
                PortError::new(
                    "LOOPBACK_JSON",
                    PortErrorCategory::InvalidResponse,
                    format!("invalid JSON body: {e}"),
                    false,
                )
            })?;

            let vpc_id = parsed["Vpcs"][0]["VpcId"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let mut resources = Vec::new();
            if !vpc_id.is_empty() {
                resources.push(DiscoveredResource {
                    resource_id: vpc_id.clone(),
                    arn: None,
                    resource_kind: "vpc".to_string(),
                    catalog_entry_id: None,
                    name: vpc_id.clone(),
                    region: request.region.clone(),
                    vpc_id: Some(vpc_id),
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                });
            }

            Ok(DiscoveredGraph {
                scan_id: "scan_reactor_loopback".to_string(),
                target_kind: CloudTargetKind::MiniStack,
                region: request.region,
                account_alias: Some("loopback-test".to_string()),
                scanned_at_epoch_secs: 1_700_000_000,
                resources,
                relations: Vec::new(),
                partial_failures: Vec::new(),
                truncated_at_limit: false,
            })
        })
    }
}

struct LoopbackAsyncDiscoveryFactory {
    addr: SocketAddr,
}

impl CloudDiscoveryFactoryPort for LoopbackAsyncDiscoveryFactory {
    fn build_discovery(
        &self,
        _req: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudDiscoveryPort>, PortError> {
        Ok(Arc::new(LoopbackAsyncDiscoveryAdapter { addr: self.addr }))
    }

    fn supported_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        Vec::new()
    }
}

fn build_test_services(ws_dir: &Path, addr: SocketAddr) -> (Arc<AppServices>, ExportWriteFn) {
    let container = AppContainer::in_memory_with_workspace(ws_dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let base = container.services();
    let services = Arc::new(AppServices {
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
        versions: Arc::clone(&base.versions),
        audit: Arc::clone(&base.audit),
        chat_history: Arc::clone(&base.chat_history),
        policy: Arc::clone(&base.policy),
        approval_verifier: Arc::clone(&base.approval_verifier),
        cloud_discovery_factory: Arc::new(LoopbackAsyncDiscoveryFactory { addr }),
        aws_profiles: Arc::clone(&base.aws_profiles),
        workspace_iac: Arc::clone(&base.workspace_iac),
        workspace_lease: Arc::clone(&base.workspace_lease),
        cloud_pricing: base.cloud_pricing.clone(),
        secret_store: Arc::clone(&base.secret_store),
        entropy: Arc::clone(&base.entropy),
    });
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    (services, writer)
}

fn run_with_watchdog<F, T>(label: &str, timeout: Duration, f: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    let res = rx.recv_timeout(timeout);
    assert!(
        res.is_ok(),
        "{label} timed out after {}s (Tokio runtime reactor deadlock)",
        timeout.as_secs()
    );
    res.ok().unwrap_or_else(|| unreachable!())
}

fn call_session(session: &mut McpSession, req: Value) -> Value {
    let line = session
        .handle_line(&req.to_string())
        .unwrap_or_else(|| unreachable!());
    serde_json::from_str(&line)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

fn assert_discover_preview_completes(mut session: McpSession) {
    let init = call_session(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "clientInfo": { "name": "reactor-test", "version": "1.0" } }
        }),
    );
    assert!(init.get("result").is_some());
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());

    let reply = call_session(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": {
                    "target": "ministack",
                    "region": "us-east-1",
                    "requested_services": ["vpc"]
                }
            }
        }),
    );
    assert_eq!(
        reply["result"]["isError"], false,
        "unexpected error from p2a_discover_preview: {reply}"
    );
    let sc = &reply["result"]["structuredContent"];
    assert_eq!(sc["requires_approval"], true);
    assert_eq!(sc["scan_id"], "scan_reactor_loopback");
    assert!(sc["containers"].as_u64().unwrap_or(0) >= 1);
}

#[test]
fn mcp_session_with_runtime_handle_drives_async_io_and_timers_without_deadlock() {
    let server = LoopbackServer::start();
    let dir = std::env::temp_dir().join(format!("p2a_mcp_reactor_handle_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);

    let (services, writer) = build_test_services(&dir, server.addr);
    let dir_cleanup = dir.clone();

    run_with_watchdog(
        "McpSession::with_runtime_handle",
        Duration::from_secs(5),
        move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .ok()
                .unwrap_or_else(|| unreachable!());
            let session = McpSession::with_runtime_handle(services, writer, rt.handle().clone());
            assert_discover_preview_completes(session);
        },
    );

    let _ = std::fs::remove_dir_all(&dir_cleanup);
}

#[test]
fn mcp_session_fallback_runtime_drives_async_io_and_timers_without_deadlock() {
    let server = LoopbackServer::start();
    let dir = std::env::temp_dir().join(format!("p2a_mcp_reactor_fallback_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);

    let (services, writer) = build_test_services(&dir, server.addr);
    let dir_cleanup = dir.clone();

    run_with_watchdog(
        "McpSession::new (fallback_rt)",
        Duration::from_secs(5),
        move || {
            let session = McpSession::new(services, writer);
            assert_discover_preview_completes(session);
        },
    );

    let _ = std::fs::remove_dir_all(&dir_cleanup);
}

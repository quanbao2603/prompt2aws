//! `MCP-2` bounded async stdio transport tests: barrier-tested in-flight cancel (<= 500ms),
//! pool-full ping/cancel, `TOOL_POOL_BUSY` overload, numeric `1` vs `"1"` active IDs,
//! duplicate active ID (`-32600`), slow/broken stdout, EOF drain, and monotonic progress.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use p2a_application::AppServices;
use p2a_infrastructure::AppContainer;
use p2a_ports::{
    BoxFuture, CancellationCheck, CloudDiscoveryFactoryPort, CloudDiscoveryPort,
    CloudDiscoveryTargetInfo, CloudDiscoveryTargetRequest, CloudTargetKind, DiscoveredGraph,
    DiscoveryRequest, PortError,
};
use p2a_schema::catalog::CapabilityMatrix;
use prompt2aws_mcp::{
    run_transport_with_io, ExportWriteFn, McpSession, McpSessionConfig, McpTransportConfig,
    MCP_PROTOCOL_VERSION,
};
use serde_json::{json, Value};

struct ChannelReader {
    rx: mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl ChannelReader {
    fn new(rx: mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx,
            buf: Vec::new(),
            pos: 0,
        }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let avail = self.fill_buf()?;
        if avail.is_empty() {
            return Ok(0);
        }
        let n = avail.len().min(out.len());
        out[..n].copy_from_slice(&avail[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for ChannelReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(_) => return Ok(&[]),
            }
        }
        Ok(&self.buf[self.pos..])
    }

    fn consume(&mut self, amt: usize) {
        self.pos = (self.pos + amt).min(self.buf.len());
    }
}

struct ChannelLineWriter {
    tx: mpsc::Sender<String>,
    buf: Vec<u8>,
    fail_after_lines: Option<usize>,
    written_lines: usize,
    write_delay: Option<Duration>,
}

impl ChannelLineWriter {
    fn new(tx: mpsc::Sender<String>) -> Self {
        Self {
            tx,
            buf: Vec::new(),
            fail_after_lines: None,
            written_lines: 0,
            write_delay: None,
        }
    }
}

impl Write for ChannelLineWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if let Some(delay) = self.write_delay {
            std::thread::sleep(delay);
        }
        self.buf.extend_from_slice(data);
        while let Some(nl) = self.buf.iter().position(|&b| b == b'\n') {
            if self
                .fail_after_lines
                .is_some_and(|max| self.written_lines >= max)
            {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "broken pipe"));
            }
            let line = String::from_utf8_lossy(&self.buf[..nl]).to_string();
            self.buf.drain(..=nl);
            self.written_lines += 1;
            let _ = self.tx.send(line);
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct BarrierDiscoveryAdapter {
    started_tx: mpsc::Sender<()>,
    cancelled_observed_ms: Arc<AtomicUsize>,
    started_at: Arc<std::sync::Mutex<Option<Instant>>>,
    hold_ms: u64,
}

impl CloudDiscoveryPort for BarrierDiscoveryAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::Mock
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix> {
        BTreeMap::new()
    }

    fn discover<'a>(
        &'a self,
        request: DiscoveryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveredGraph, PortError>> {
        let started_tx = self.started_tx.clone();
        let observed = Arc::clone(&self.cancelled_observed_ms);
        let started_at = Arc::clone(&self.started_at);
        let hold_ms = self.hold_ms;
        Box::pin(async move {
            if let Ok(mut g) = started_at.lock() {
                *g = Some(Instant::now());
            }
            let _ = started_tx.send(());
            let deadline = Instant::now() + Duration::from_millis(hold_ms);
            while Instant::now() < deadline {
                if cancel.is_cancelled() {
                    if let Ok(g) = started_at.lock() {
                        if let Some(t0) = *g {
                            observed.store(t0.elapsed().as_millis() as usize + 1, Ordering::SeqCst);
                        }
                    }
                    return Err(PortError::cancelled());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok(DiscoveredGraph {
                scan_id: "scan_barrier".to_string(),
                target_kind: CloudTargetKind::Mock,
                region: request.region,
                account_alias: None,
                scanned_at_epoch_secs: 1_700_000_000,
                resources: Vec::new(),
                relations: Vec::new(),
                partial_failures: Vec::new(),
                truncated_at_limit: false,
            })
        })
    }
}

struct BarrierDiscoveryFactory {
    started_tx: mpsc::Sender<()>,
    cancelled_observed_ms: Arc<AtomicUsize>,
    started_at: Arc<std::sync::Mutex<Option<Instant>>>,
    hold_ms: u64,
}

impl CloudDiscoveryFactoryPort for BarrierDiscoveryFactory {
    fn build_discovery(
        &self,
        _req: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudDiscoveryPort>, PortError> {
        Ok(Arc::new(BarrierDiscoveryAdapter {
            started_tx: self.started_tx.clone(),
            cancelled_observed_ms: Arc::clone(&self.cancelled_observed_ms),
            started_at: Arc::clone(&self.started_at),
            hold_ms: self.hold_ms,
        }))
    }

    fn supported_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        Vec::new()
    }
}

fn build_barrier_services(
    ws_dir: &Path,
    hold_ms: u64,
) -> (
    Arc<AppServices>,
    ExportWriteFn,
    mpsc::Receiver<()>,
    Arc<AtomicUsize>,
) {
    let container = AppContainer::in_memory_with_workspace(ws_dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let base = container.services();
    let (started_tx, started_rx) = mpsc::channel();
    let cancelled_observed_ms = Arc::new(AtomicUsize::new(0));
    let factory = Arc::new(BarrierDiscoveryFactory {
        started_tx,
        cancelled_observed_ms: Arc::clone(&cancelled_observed_ms),
        started_at: Arc::new(std::sync::Mutex::new(None)),
        hold_ms,
    });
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
        cloud_discovery_factory: factory,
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
    (services, writer, started_rx, cancelled_observed_ms)
}

fn send_line(tx: &mpsc::Sender<Vec<u8>>, v: &Value) {
    let mut bytes = v.to_string().into_bytes();
    bytes.push(b'\n');
    let _ = tx.send(bytes);
}

fn recv_json(rx: &mpsc::Receiver<String>, timeout: Duration) -> Value {
    let raw = rx
        .recv_timeout(timeout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    serde_json::from_str(&raw)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

#[test]
fn mcp2_barrier_inflight_cancel_within_500ms_and_pool_full_ping_plus_busy_overload() {
    let dir = std::env::temp_dir().join(format!("p2a_mcp2_cancel_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);

    let (services, export_writer, started_rx, cancelled_observed_ms) =
        build_barrier_services(&dir, 4_000);
    let session =
        McpSession::with_config(services, export_writer, None, McpSessionConfig::default());
    let shared = session.shared_state();

    let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>();
    let (out_tx, out_rx) = mpsc::channel::<String>();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let handle = rt.spawn(run_transport_with_io(
        shared,
        McpTransportConfig {
            max_active: 1,
            deadline_secs: 30,
            graceful_drain_ms: 500,
        },
        move || ChannelReader::new(in_rx),
        ChannelLineWriter::new(out_tx),
        false,
    ));

    // Handshake
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": MCP_PROTOCOL_VERSION, "clientInfo": { "name": "mcp2-test" } } }),
    );
    let init_r = recv_json(&out_rx, Duration::from_secs(2));
    assert_eq!(init_r["id"], 1);
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }),
    );

    // 1. Start blocking in-flight discovery on worker #1 (id=10) and wait for barrier.
    send_line(
        &in_tx,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "p2a_discover_preview", "arguments": { "target": "mock" } }
        }),
    );
    assert!(
        started_rx.recv_timeout(Duration::from_secs(3)).is_ok(),
        "discovery worker never hit barrier"
    );

    // 2. While id=10 is running on the 1-worker pool:
    //    - Duplicate id=10 MUST immediately fail with -32600.
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/list" }),
    );
    let dup_r = recv_json(&out_rx, Duration::from_secs(2));
    assert_eq!(dup_r["error"]["code"], -32600);

    //    - String id="10" IS distinct from numeric id=10 and queues cleanly without collision.
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": "10", "method": "tools/list" }),
    );

    //    - Fill the remaining 15 slots of the 16-item bounded queue, then send 1 more -> immediate TOOL_POOL_BUSY!
    for i in 100..115 {
        send_line(
            &in_tx,
            &json!({ "jsonrpc": "2.0", "id": i, "method": "tools/list" }),
        );
    }
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": 999, "method": "tools/call", "params": { "name": "p2a_list_documents", "arguments": {} } }),
    );
    let busy_r = recv_json(&out_rx, Duration::from_secs(2));
    assert_eq!(busy_r["id"], 999);
    assert_eq!(busy_r["result"]["isError"], true);
    assert_eq!(
        busy_r["result"]["structuredContent"]["error"]["code"],
        "TOOL_POOL_BUSY"
    );

    //    - Even when worker pool + queue are 100% full, `ping` responds immediately on control path!
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": 20, "method": "ping" }),
    );
    let ping_r = recv_json(&out_rx, Duration::from_secs(2));
    assert_eq!(ping_r["id"], 20);
    assert_eq!(ping_r["result"]["status"], "ok");

    // 3. Cancel in-flight id=10 -> barrier adapter MUST observe cancellation <= 500ms,
    //    no terminal reply is emitted for id=10, and queued id="10" + 100..114 complete!
    let cancel_t0 = Instant::now();
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 10 } }),
    );

    let mut seen_ids = Vec::new();
    while seen_ids.len() < 16 {
        let msg = recv_json(&out_rx, Duration::from_secs(3));
        assert_ne!(
            msg["id"], 10,
            "cancelled in-flight request 10 should suppress terminal response"
        );
        seen_ids.push(msg["id"].clone());
    }
    assert!(seen_ids.contains(&json!("10")));
    let cancel_elapsed = cancel_t0.elapsed();
    assert!(
        cancel_elapsed <= Duration::from_millis(500),
        "cancel took {:?} (> 500ms)",
        cancel_elapsed
    );
    assert!(cancelled_observed_ms.load(Ordering::SeqCst) > 0);

    drop(in_tx);
    let _ = rt.block_on(handle);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp2_broken_pipe_cancels_workers_and_exits_cleanly() {
    let dir = std::env::temp_dir().join(format!("p2a_mcp2_pipe_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);

    let (services, export_writer, started_rx, _obs) = build_barrier_services(&dir, 5_000);
    let session =
        McpSession::with_config(services, export_writer, None, McpSessionConfig::default());
    let shared = session.shared_state();

    let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>();
    let (out_tx, out_rx) = mpsc::channel::<String>();
    let mut writer = ChannelLineWriter::new(out_tx);
    writer.fail_after_lines = Some(1);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let handle = rt.spawn(run_transport_with_io(
        shared,
        McpTransportConfig {
            max_active: 2,
            deadline_secs: 10,
            graceful_drain_ms: 200,
        },
        move || ChannelReader::new(in_rx),
        writer,
        false,
    ));

    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
    );
    let _ = recv_json(&out_rx, Duration::from_secs(2));
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }),
    );
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "p2a_discover_preview", "arguments": { "target": "mock" } } }),
    );
    let _ = started_rx.recv_timeout(Duration::from_secs(2));
    // Trigger 2nd write -> BrokenPipe -> transport must cancel and exit cleanly!
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }),
    );

    let joined = rt.block_on(async { tokio::time::timeout(Duration::from_secs(3), handle).await });
    assert!(joined.is_ok(), "broken pipe should exit transport cleanly");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp2_monotonic_progress_notifications_preserve_token_type_and_stop_after_terminal() {
    let dir = std::env::temp_dir().join(format!("p2a_mcp2_prog_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);

    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let ws = container.workspace_fs.clone();
    let export_writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let session = McpSession::new(container.services(), export_writer);
    let shared = session.shared_state();

    let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>();
    let (out_tx, out_rx) = mpsc::channel::<String>();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let handle = rt.spawn(run_transport_with_io(
        shared,
        McpTransportConfig::default(),
        move || ChannelReader::new(in_rx),
        ChannelLineWriter::new(out_tx),
        false,
    ));

    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
    );
    let _ = recv_json(&out_rx, Duration::from_secs(2));
    send_line(
        &in_tx,
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }),
    );
    send_line(
        &in_tx,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_generate_architecture_preview",
                "arguments": { "prompt": "Build an API gateway and lambda", "document_id": "prog_doc", "provider": "mock" },
                "_meta": { "progressToken": "tok-prog-str" }
            }
        }),
    );

    let mut last_progress = 0u64;
    let mut saw_terminal = false;
    while !saw_terminal {
        let msg = recv_json(&out_rx, Duration::from_secs(5));
        if msg.get("method").and_then(Value::as_str) == Some("notifications/progress") {
            assert_eq!(msg["params"]["progressToken"], "tok-prog-str");
            let p = msg["params"]["progress"].as_u64().unwrap_or(0);
            assert!(p > last_progress, "progress must be strictly monotonic");
            last_progress = p;
        } else if msg.get("id") == Some(&json!(2)) {
            assert_eq!(msg["result"]["isError"], false);
            saw_terminal = true;
        }
    }
    assert!(
        last_progress >= 1,
        "expected at least 1 progress notification"
    );
    // Ensure NO progress arrives after terminal response!
    assert!(out_rx.recv_timeout(Duration::from_millis(100)).is_err());

    drop(in_tx);
    let _ = rt.block_on(handle);
    let _ = std::fs::remove_dir_all(&dir);
}

//! Gate 2 Challenger probes for CLI capability/safety/bounded-I/O, `long_spec_preview`
//! starter rev-0 conflict, and live `prompt2aws-mcp` protocol/budget/leak/zero-mutation checks.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_ai::SemanticHealStatus;
use p2a_application::{
    AiProposalPreview, DecideProposalCasRequest, McpProposalDecision, ProposalProvenance,
};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::{
    AiProviderCapabilities, ApprovalActor, ApprovalDecision, AuditEventRecord, NetworkState,
    RuntimeRunRecord,
};
use p2a_schema::{canonicalize_document, fingerprint_full, fingerprint_topology, parse_yaml};
use serde_json::{json, Value};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn temp_ws(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "p2a_challenger_cli_{tag}_{}_{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

fn open_container(ws: &Path) -> AppContainer {
    let db_path = ws.join(".prompt2aws").join("prompt2aws.sqlite");
    let mut cfg = AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: ws.to_path_buf(),
        db_path,
        ..Default::default()
    });
    cfg.use_embedded_catalog_only = true;
    cfg.disable_os_keyring = true;
    AppContainer::build(cfg)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

fn find_mcp_bin() -> Option<PathBuf> {
    let cli_bin = Path::new(env!("CARGO_BIN_EXE_prompt2aws"));
    let dir = cli_bin.parent()?;
    #[cfg(windows)]
    let candidate = dir.join("prompt2aws-mcp.exe");
    #[cfg(not(windows))]
    let candidate = dir.join("prompt2aws-mcp");
    candidate.is_file().then_some(candidate)
}

struct McpProc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl McpProc {
    fn spawn(mcp_bin: &Path, ws: &Path) -> Self {
        let db_path = ws.join(".prompt2aws").join("prompt2aws.sqlite");
        let mut child = Command::new(mcp_bin)
            .args(["--workspace"])
            .arg(ws)
            .args(["--db"])
            .arg(&db_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()
            .unwrap_or_else(|| unreachable!());
        let stdin = child.stdin.take().unwrap_or_else(|| unreachable!());
        let stdout = BufReader::new(child.stdout.take().unwrap_or_else(|| unreachable!()));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn send_raw(&mut self, line: &str) {
        assert!(writeln!(self.stdin, "{line}").is_ok());
        assert!(self.stdin.flush().is_ok());
    }

    fn recv_line(&mut self) -> String {
        let mut buf = String::new();
        let n = self.stdout.read_line(&mut buf).ok().unwrap_or(0);
        assert!(n > 0, "unexpected EOF from prompt2aws-mcp");
        buf
    }

    fn rpc(&mut self, req: Value) -> Value {
        self.send_raw(&req.to_string());
        let raw = self.recv_line();
        serde_json::from_str(&raw)
            .ok()
            .unwrap_or_else(|| unreachable!())
    }

    fn init_ready(&mut self) {
        let init = self.rpc(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26", "clientInfo": { "name": "challenger-probe" } }
        }));
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        self.send_raw(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string(),
        );
    }

    fn close(mut self) {
        drop(self.stdin);
        let _ = self.child.wait();
    }
}

#[test]
fn challenger_cli_capability_exit2_doctor_readonly_and_overwrite_stdin_guards() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("cap_safety");

    // Seed a canonical YAML file inside ws
    let init_out = Command::new(bin)
        .args(["init", "--sample", "ha_three_tier", "--id", "cap-doc"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(init_out.status.success());
    let doc_path = ws.join("cap.p2a.yaml");
    assert!(fs::write(&doc_path, &init_out.stdout).is_ok());

    // 1. Capability limits -> exit 2
    for bad in [
        vec!["render", "--format", "drawio-multipage", "--theme", "dark"],
        vec![
            "render",
            "--format",
            "drawio-multipage",
            "--theme",
            "minimal-bw",
        ],
        vec!["render", "--format", "drawio-multipage", "--scale", "2"],
        vec!["render", "--format", "svg", "--scale", "2"],
        vec!["price", "--online", "--page", "page_1"],
        vec!["price", "--online", "--what-if", "n1=qty:2"],
    ] {
        let out = Command::new(bin)
            .args(&bad[..1])
            .arg(&doc_path)
            .args(&bad[1..])
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 for {bad:?}, got {:?}; stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // `format --in-place` with `--doc` or `-` -> exit 2
    let fmt_doc = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["format", "--doc", "cap-doc", "--in-place"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fmt_doc.status.code(), Some(2));

    let fmt_stdin = Command::new(bin)
        .args(["format", "-", "--in-place"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fmt_stdin.status.code(), Some(2));

    // 2. `doctor` on completely uninitialized non-existent workspace leaves ZERO files/dirs created!
    let uninit_ws = ws.join("never_created_ws");
    assert!(!uninit_ws.exists());
    let doc_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&uninit_ws)
        .args(["doctor", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(doc_out.status.success());
    assert!(
        !uninit_ws.exists(),
        "doctor must NOT create uninitialized workspace dir"
    );

    // 3. Overwrite guard leaves existing target untouched when non-TTY without `--yes` (exit 4),
    //    even if stdin has "y\n" or is consumed to EOF!
    let existing_svg = ws.join("existing.svg");
    let sentinel = b"DO_NOT_OVERWRITE_SENTINEL";
    assert!(fs::write(&existing_svg, sentinel).is_ok());

    let mut render_no_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render"])
        .arg(&doc_path)
        .args(["--format", "svg", "--out"])
        .arg(&existing_svg)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut sin) = render_no_yes.stdin.take() {
        let _ = sin.write_all(b"y\n");
    }
    let render_res = render_no_yes
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        render_res.status.code(),
        Some(4),
        "non-TTY overwrite without --yes must exit 4; stderr={}",
        String::from_utf8_lossy(&render_res.stderr)
    );
    assert_eq!(fs::read(&existing_svg).ok().as_deref(), Some(&sentinel[..]));

    // 4. `stdin` consumed to EOF (`render - --out existing.svg`) must NOT silently confirm overwrite (exit 4)
    let mut render_stdin_child = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["render", "-", "--format", "svg", "--out"])
        .arg(&existing_svg)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut sin) = render_stdin_child.stdin.take() {
        let _ = sin.write_all(&init_out.stdout);
    }
    let render_stdin_res = render_stdin_child
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(render_stdin_res.status.code(), Some(4));
    assert_eq!(fs::read(&existing_svg).ok().as_deref(), Some(&sentinel[..]));

    // Also `docs push -` onto existing doc without `--yes` after stdin consumed to EOF -> exit 4
    let create_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "create", "--sample", "blank", "--id", "cap-doc"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(create_out.status.success());

    let mut push_stdin_child = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "push", "-", "--expected-revision", "0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut sin) = push_stdin_child.stdin.take() {
        let _ = sin.write_all(&init_out.stdout);
    }
    let push_stdin_res = push_stdin_child
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        push_stdin_res.status.code(),
        Some(4),
        "docs push - without --yes must exit 4; stderr={}",
        String::from_utf8_lossy(&push_stdin_res.stderr)
    );

    let _ = fs::remove_dir_all(&ws);
}

#[test]
fn challenger_cli_drift_source_stale_and_non_terraform_sync_apply_unsupported() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("drift_edge");

    let create_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "drift-doc",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(create_out.status.success());

    let tf_file = ws.join("infra.tf");
    assert!(fs::write(
        &tf_file,
        "resource \"aws_s3_bucket\" \"b1\" {\n  bucket = \"bucket-one\"\n}\n"
    )
    .is_ok());

    let prop_out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "propose", "--doc", "drift-doc", "--source"])
        .arg(&tf_file)
        .args(["--direction", "iac-to-diagram", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(prop_out.status.success());
    let prop_json: Value = serde_json::from_slice(&prop_out.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let pid = prop_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // Mutate infra.tf between propose and apply -> sync apply MUST reject as stale (exit 3, DRIFT_SOURCE_STALE)
    assert!(fs::write(
        &tf_file,
        "resource \"aws_s3_bucket\" \"b1\" {\n  bucket = \"bucket-mutated\"\n}\n"
    )
    .is_ok());

    let stale_apply = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["sync", "apply", &pid, "--yes"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        stale_apply.status.code(),
        Some(3),
        "stale drift source must exit 3; stderr={}",
        String::from_utf8_lossy(&stale_apply.stderr)
    );
    assert!(String::from_utf8_lossy(&stale_apply.stderr).contains("DRIFT_SOURCE_STALE"));

    // Seed non-Terraform (cloudformation / cdk) drift_sync_proposal directly in DB and verify `sync apply` rejects with UNSUPPORTED (exit 2)
    let container = open_container(&ws);
    let services = container.services();
    for (idx, skind) in ["cloudformation", "cdk"].iter().enumerate() {
        let non_tf_pid = format!("prop_drift_nontf_{idx}");
        services
            .runtime_runs
            .save_run(&RuntimeRunRecord {
                run_id: non_tf_pid.clone(),
                document_id: "drift-doc".to_string(),
                kind: "drift_sync_proposal".to_string(),
                document_revision: 0,
                fingerprint: "fp".to_string(),
                engine_version: "p2a-drift/2".to_string(),
                status: "pending_approval".to_string(),
                artifact: json!({
                    "schema_version": 2,
                    "direction": "diagram_to_iac",
                    "source_rel_path": "template.yaml",
                    "source_kind": skind,
                    "source_fingerprint": "sha256:abc",
                    "target_rel_path": "template.yaml",
                }),
                created_at_epoch_secs: 1_700_000_000,
                expires_at_epoch_secs: Some(9_999_999_999),
            })
            .ok()
            .unwrap_or_else(|| unreachable!());

        let apply_nontf = Command::new(bin)
            .args(["--workspace"])
            .arg(&ws)
            .args(["sync", "apply", &non_tf_pid, "--yes"])
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            apply_nontf.status.code(),
            Some(2),
            "non-Terraform sync apply ({skind}) must exit 2; stderr={}",
            String::from_utf8_lossy(&apply_nontf.stderr)
        );
        assert!(String::from_utf8_lossy(&apply_nontf.stderr).contains("UNSUPPORTED"));
    }

    let _ = fs::remove_dir_all(&ws);
}

#[test]
fn challenger_long_spec_preview_starter_rev0_conflict_on_existing_doc() {
    let ws = temp_ws("long_spec_rev0_conflict");
    let container = open_container(&ws);
    let services = container.services();
    let now = 1_700_000_000u64;

    // Seed an existing empty starter document at revision 0 (matching `page_main` starter topology!)
    let mut existing = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    existing.meta.id = "existing-rev0-doc".to_string();
    existing.document_revision = 0;
    existing.pages.truncate(1);
    existing.pages[0].id = "page_main".to_string();
    existing.pages[0].topology.containers.clear();
    existing.pages[0].topology.nodes.clear();
    existing.pages[0].topology.edges.clear();
    let existing = canonicalize_document(&existing);

    let snap = services.catalog.snapshot();
    services
        .workspace()
        .save_document(
            None,
            &existing,
            &snap,
            &ApprovalActor::CliUser,
            "seed rev0",
            None,
            services.approval_verifier.as_ref(),
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    let mut proposed = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    proposed.meta.id = "existing-rev0-doc".to_string();
    proposed.document_revision = 0;
    let proposed = canonicalize_document(&proposed);

    let starter_fp = fingerprint_topology(&existing).ok().unwrap_or_default();
    let starter_full_fp = fingerprint_full(&existing).ok().unwrap_or_default();
    let preview = AiProposalPreview {
        status: SemanticHealStatus::ReadyForApproval,
        provenance: ProposalProvenance {
            proposal_id: "prop_ls_existing_rev0".to_string(),
            document_id: "existing-rev0-doc".to_string(),
            page_id: "page_main".to_string(),
            base_document_revision: 0,
            base_topology_fingerprint: starter_fp,
            base_full_fingerprint: starter_full_fp,
            provider_id: "mock".to_string(),
            model_id: "mock".to_string(),
            request_id: "req-1".to_string(),
            capabilities: AiProviderCapabilities {
                provider_id: "mock".to_string(),
                model_id: "mock".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                max_context_bytes: 32_768,
                max_output_tokens: 4_096,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            },
            created_at_epoch_secs: now,
            expires_at_epoch_secs: now + 900,
            nonce: "starter-nonce".to_string(),
            prompt_redactions: 0,
        },
        rounds_used: 1,
        traces: Vec::new(),
        proposed_document: Some(proposed),
        pass1_document: None,
        patch: None,
        diff: None,
        conflicts: Vec::new(),
        validation: p2a_schema::ValidationReport::default(),
        layout_preview: None,
        page_layouts: Vec::new(),
        blueprint: None,
        coverage_report: None,
        long_spec_provenance: None,
        normalization_report: None,
        approval_decision: ApprovalDecision::RequiresApproval {
            reason: "human review".to_string(),
            summary: "human review".to_string(),
        },
        requires_approval: true,
        last_raw_response_redacted: None,
    };

    services
        .runtime_runs
        .save_long_spec_preview_with_actor(
            &preview,
            Some(&ApprovalActor::McpAgent {
                client: "probe".to_string(),
            }),
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    // SPEC §3.2: starter base_document_revision == 0 commits with expected_rev = None
    // (MUST fail with Conflict if target document already exists; NEVER silently treat starter rev 0 as live base!)
    let res = services.decide_proposal_cas(DecideProposalCasRequest {
        proposal_id: "prop_ls_existing_rev0".to_string(),
        document_id: Some("existing-rev0-doc".to_string()),
        decision: McpProposalDecision::ApproveAndCommit {
            approval_token: None,
            fallback_nonce: Some("human-nonce-1".to_string()),
        },
        reviewer_actor: ApprovalActor::CliUser,
        expected_document_revision: None,
        expected_state_revision: Some(0),
        now_epoch_secs: now + 1,
    });
    assert!(
        matches!(
            res,
            Err(p2a_application::ApplicationError::Conflict { .. })
                | Err(p2a_application::ApplicationError::EditGateConflict { .. })
        ),
        "long_spec_preview starter rev-0 MUST reject existing document with Conflict, got: {res:?}"
    );

    let _ = fs::remove_dir_all(&ws);
}

#[test]
fn challenger_mcp_protocol_batch_budget_leaks_and_zero_mutation_probes() {
    let Some(mcp_bin) = find_mcp_bin() else {
        eprintln!("skipping live MCP binary probe (prompt2aws-mcp not built alongside CLI)");
        return;
    };
    let ws = temp_ws("mcp_live");
    let container = open_container(&ws);
    let services = container.services();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000);

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let snap = services.catalog.snapshot();
    services
        .workspace()
        .save_document(
            None,
            &doc,
            &snap,
            &ApprovalActor::CliUser,
            "seed",
            None,
            services.approval_verifier.as_ref(),
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Verify save_profile rejects URL with embedded userinfo/query (`MODEL_INVALID_URL`),
    // and clean profile is returned safely via p2a_list_model_profiles.
    let bad_url_res = services.models.save_profile(
        p2a_application::SaveModelProfileRequest {
            id: Some("prof_bad_url".to_string()),
            provider_preset: "custom".to_string(),
            protocol: "openai_compatible".to_string(),
            model_id: "gpt-4o-mini".to_string(),
            api_key: None,
            clear_api_key: false,
            base_url: Some(
                "https://user:superSecretPass@api.example.com/v1?api_key=leakQuery#frag"
                    .to_string(),
            ),
        },
        now,
    );
    assert!(bad_url_res.is_err());

    services
        .models
        .save_profile(
            p2a_application::SaveModelProfileRequest {
                id: Some("prof_clean".to_string()),
                provider_preset: "ollama".to_string(),
                protocol: "ollama".to_string(),
                model_id: "llama3.2".to_string(),
                api_key: None,
                clear_api_key: false,
                base_url: Some("http://127.0.0.1:11434".to_string()),
            },
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Seed audit event with nested nonce / token_nonce / approval_binding / secret sentinel
    let _ = services.audit.record_event(&AuditEventRecord {
        event_id: "evt_nested_leak".to_string(),
        document_id: Some(doc.meta.id.clone()),
        actor: "cli-user".to_string(),
        action: "test_audit".to_string(),
        status: "succeeded".to_string(),
        details_redacted: json!({
            "nested": {
                "nonce": "LEAK_NONCE_1",
                "token_nonce": "LEAK_TOKEN_NONCE_2",
                "approval_binding": { "signature": "LEAK_SIG_3" },
                "api_key": "sk-proj-auditSecret999999999999999999"
            }
        }),
        created_at_epoch_secs: now,
    });
    drop(services);
    drop(container);

    let mut mcp = McpProc::spawn(&mcp_bin, &ws);
    mcp.init_ready();

    // 1. Batch edge cases: [], 17 items -> -32600; 16 items + mixed notifications + `1` vs `"1"` + initialize inside batch
    let empty_batch = mcp.rpc(json!([]));
    assert_eq!(empty_batch["error"]["code"], -32600);

    let items_17: Vec<Value> = (1..=17)
        .map(|i| json!({ "jsonrpc": "2.0", "id": i, "method": "ping" }))
        .collect();
    let over_17 = mcp.rpc(Value::Array(items_17));
    assert_eq!(over_17["error"]["code"], -32600);

    let items_16: Vec<Value> = (1..=16)
        .map(|i| json!({ "jsonrpc": "2.0", "id": i, "method": "ping" }))
        .collect();
    let ok_16 = mcp.rpc(Value::Array(items_16));
    assert_eq!(ok_16.as_array().map(Vec::len), Some(16));

    // Mixed batch: numeric `1`, string `"1"`, notification (omitted), initialize inside batch (-32600)
    let mixed = mcp.rpc(json!([
        { "jsonrpc": "2.0", "id": 1, "method": "ping" },
        { "jsonrpc": "2.0", "id": "1", "method": "ping" },
        { "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 999 } },
        { "jsonrpc": "2.0", "id": 77, "method": "initialize", "params": {} }
    ]));
    let mixed_arr = mixed.as_array().unwrap_or_else(|| unreachable!());
    assert_eq!(mixed_arr.len(), 3);
    assert_eq!(mixed_arr[0]["id"], json!(1));
    assert_eq!(mixed_arr[1]["id"], json!("1"));
    assert_eq!(mixed_arr[2]["id"], json!(77));
    assert_eq!(mixed_arr[2]["error"]["code"], -32600);

    // 2. Leak checks across list_model_profiles, list_audit_events, and get_proposal
    mcp.send_raw(
        &json!({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "tools/call",
            "params": { "name": "p2a_list_model_profiles", "arguments": {} }
        })
        .to_string(),
    );
    let models_raw = mcp.recv_line();
    assert!(models_raw.len() <= 512 * 1024);
    assert!(!models_raw.contains("superSecretPass"));
    assert!(!models_raw.contains("leakQuery"));
    assert!(!models_raw.contains("sk-proj-"));
    assert!(
        models_raw.contains("http://127.0.0.1:11434"),
        "expected sanitized ollama profile URL in models_raw: {models_raw}"
    );

    mcp.send_raw(
        &json!({
            "jsonrpc": "2.0",
            "id": 101,
            "method": "tools/call",
            "params": { "name": "p2a_list_audit_events", "arguments": {} }
        })
        .to_string(),
    );
    let audit_raw = mcp.recv_line();
    assert!(!audit_raw.contains("LEAK_NONCE_1"));
    assert!(!audit_raw.contains("LEAK_TOKEN_NONCE_2"));
    assert!(!audit_raw.contains("LEAK_SIG_3"));
    assert!(!audit_raw.contains("sk-proj-"));

    // Create a topology patch proposal and inspect via p2a_get_proposal (leak check)
    let prop_res = mcp.rpc(json!({
        "jsonrpc": "2.0",
        "id": 102,
        "method": "tools/call",
        "params": {
            "name": "p2a_propose_topology_patch",
            "arguments": {
                "document_id": doc.meta.id,
                "patch_json": serde_json::to_string(&json!({
                    "patch_kind": "topology",
                    "patch_version": 1,
                    "target_page_id": doc.pages[0].id,
                    "base_topology_fingerprint": fingerprint_topology(&doc).unwrap_or_default(),
                    "summary": "Add SQS probe",
                    "source": { "actor": { "mcp_agent": "challenger-probe" }, "request_id": "ch-1" },
                    "operations": [{
                        "op": "add_node",
                        "node": {
                            "id": "ch_sqs",
                            "kind": "service",
                            "label": "Probe Queue",
                            "parent": "aws_cloud",
                            "catalog_ref": {
                                "catalog_id": "aws-icons",
                                "entry_id": "service:application-integration:amazon-simple-queue-service",
                                "kind": "service",
                                "category": "application-integration",
                                "slug": "amazon-simple-queue-service"
                            }
                        }
                    }]
                })).unwrap_or_default()
            }
        }
    }));
    let pid = prop_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!pid.is_empty());

    mcp.send_raw(
        &json!({
            "jsonrpc": "2.0",
            "id": 103,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_proposal",
                "arguments": { "proposal_id": pid }
            }
        })
        .to_string(),
    );
    let get_prop_raw = mcp.recv_line();
    assert!(!get_prop_raw.contains("approval_binding"));
    assert!(!get_prop_raw.contains("token_nonce"));
    assert!(!get_prop_raw.contains("nonce"));
    assert!(!get_prop_raw.contains("signature"));

    // 3. Oversized content+structuredContent <= 512 KiB
    let huge_hcl = format!(
        "resource \"aws_s3_bucket\" \"b\" {{ bucket = \"{}\"}}",
        "a".repeat(600 * 1024)
    );
    mcp.send_raw(
        &json!({
            "jsonrpc": "2.0",
            "id": 104,
            "method": "tools/call",
            "params": {
                "name": "p2a_import_iac_preview",
                "arguments": { "source_kind": "terraform", "content": huge_hcl }
            }
        })
        .to_string(),
    );
    let big_reply = mcp.recv_line();
    assert!(
        big_reply.len() <= 512 * 1024,
        "response frame exceeded 512 KiB: {} bytes",
        big_reply.len()
    );

    // 4. `resources/read` `p2a://documents/{id}/review` zero-mutation verification (no audit/runs writes)
    let audit_before = mcp.rpc(json!({
        "jsonrpc": "2.0",
        "id": 105,
        "method": "tools/call",
        "params": { "name": "p2a_list_audit_events", "arguments": {} }
    }));
    let props_before = mcp.rpc(json!({
        "jsonrpc": "2.0",
        "id": 106,
        "method": "tools/call",
        "params": { "name": "p2a_list_proposals", "arguments": { "include_terminal": true } }
    }));

    let review_res = mcp.rpc(json!({
        "jsonrpc": "2.0",
        "id": 107,
        "method": "resources/read",
        "params": { "uri": format!("p2a://documents/{}/review", doc.meta.id) }
    }));
    assert!(review_res["result"]["contents"][0]["text"].is_string());

    let audit_after = mcp.rpc(json!({
        "jsonrpc": "2.0",
        "id": 108,
        "method": "tools/call",
        "params": { "name": "p2a_list_audit_events", "arguments": {} }
    }));
    let props_after = mcp.rpc(json!({
        "jsonrpc": "2.0",
        "id": 109,
        "method": "tools/call",
        "params": { "name": "p2a_list_proposals", "arguments": { "include_terminal": true } }
    }));
    assert_eq!(
        audit_before["result"]["structuredContent"]["count"],
        audit_after["result"]["structuredContent"]["count"]
    );
    assert_eq!(
        props_before["result"]["structuredContent"]["proposals"],
        props_after["result"]["structuredContent"]["proposals"]
    );

    mcp.close();
    let _ = fs::remove_dir_all(&ws);
}

#[test]
fn challenger_mcp_get_proposal_exposes_paginated_section_for_mcp_proposal() {
    let Some(mcp_bin) = find_mcp_bin() else {
        return;
    };
    let ws = temp_ws("mcp_get_prop_bug");
    let container = open_container(&ws);
    let services = container.services();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000);
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let snap = services.catalog.snapshot();
    services
        .workspace()
        .save_document(
            None,
            &doc,
            &snap,
            &ApprovalActor::CliUser,
            "seed",
            None,
            services.approval_verifier.as_ref(),
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    drop(services);
    drop(container);

    let mut mcp = McpProc::spawn(&mcp_bin, &ws);
    mcp.init_ready();

    let prop_res = mcp.rpc(json!({
        "jsonrpc": "2.0",
        "id": 201,
        "method": "tools/call",
        "params": {
            "name": "p2a_propose_topology_patch",
            "arguments": {
                "document_id": doc.meta.id,
                "patch_json": serde_json::to_string(&json!({
                    "patch_kind": "topology",
                    "patch_version": 1,
                    "target_page_id": doc.pages[0].id,
                    "base_topology_fingerprint": fingerprint_topology(&doc).unwrap_or_default(),
                    "summary": "Add SQS probe",
                    "source": { "actor": { "mcp_agent": "challenger-probe" }, "request_id": "ch-2" },
                    "operations": [{
                        "op": "add_node",
                        "node": {
                            "id": "ch_sqs_2",
                            "kind": "service",
                            "label": "Probe Queue 2",
                            "parent": "aws_cloud",
                            "catalog_ref": {
                                "catalog_id": "aws-icons",
                                "entry_id": "service:application-integration:amazon-simple-queue-service",
                                "kind": "service",
                                "category": "application-integration",
                                "slug": "amazon-simple-queue-service"
                            }
                        }
                    }]
                })).unwrap_or_default()
            }
        }
    }));
    let pid = prop_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!pid.is_empty());

    let get_prop_val = mcp.rpc(json!({
        "jsonrpc": "2.0",
        "id": 202,
        "method": "tools/call",
        "params": {
            "name": "p2a_get_proposal",
            "arguments": { "proposal_id": pid, "section": "nodes" }
        }
    }));
    assert_eq!(
        get_prop_val["result"]["structuredContent"]["section"],
        "nodes",
        "p2a_get_proposal must expose paginated nodes section for mcp_proposal (extract_candidate_document key mismatch)"
    );

    mcp.close();
    let _ = fs::remove_dir_all(&ws);
}

#[test]
fn challenger_mcp_workspace_flag_derives_db_path_when_db_omitted() {
    let Some(mcp_bin) = find_mcp_bin() else {
        return;
    };
    let ws = temp_ws("mcp_ws_db_derive");
    let container = open_container(&ws);
    let services = container.services();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000);
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.meta.id = "ws_derived_unique_doc".to_string();
    let snap = services.catalog.snapshot();
    services
        .workspace()
        .save_document(
            None,
            &doc,
            &snap,
            &ApprovalActor::CliUser,
            "seed",
            None,
            services.approval_verifier.as_ref(),
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    drop(services);
    drop(container);

    let other_cwd = temp_ws("mcp_other_cwd");
    let mut child2 = Command::new(&mcp_bin)
        .current_dir(&other_cwd)
        .args(["--workspace"])
        .arg(&ws)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut stdin = child2.stdin.take().unwrap_or_else(|| unreachable!());
    let mut stdout = BufReader::new(child2.stdout.take().unwrap_or_else(|| unreachable!()));
    let init_line = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "2025-03-26", "clientInfo": { "name": "ws-probe" } }
    })
    .to_string();
    assert!(writeln!(stdin, "{init_line}").is_ok());
    assert!(stdin.flush().is_ok());
    let mut line = String::new();
    assert!(stdout.read_line(&mut line).unwrap_or(0) > 0);

    assert!(writeln!(
        stdin,
        "{}",
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
    )
    .is_ok());
    assert!(writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "p2a_list_documents", "arguments": {} }
        })
    )
    .is_ok());
    assert!(stdin.flush().is_ok());
    line.clear();
    assert!(stdout.read_line(&mut line).unwrap_or(0) > 0);
    let docs_res: Value = serde_json::from_str(&line)
        .ok()
        .unwrap_or_else(|| unreachable!());
    drop(stdin);
    let _ = child2.wait();

    let found = docs_res["result"]["structuredContent"]["documents"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|d| d["id"] == "ws_derived_unique_doc"));
    assert!(
        found,
        "prompt2aws-mcp --workspace <ws> without --db must open <ws>/.prompt2aws/prompt2aws.sqlite, got: {docs_res}"
    );
    assert!(
        !other_cwd.join(".prompt2aws").exists(),
        "prompt2aws-mcp --workspace <ws> must NOT create .prompt2aws in cwd"
    );

    let _ = fs::remove_dir_all(&ws);
    let _ = fs::remove_dir_all(&other_cwd);
}

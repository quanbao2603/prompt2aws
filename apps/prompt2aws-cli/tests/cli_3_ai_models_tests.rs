//! `CLI-3` integration tests for `ask`, `models`, `auth test`, `generate`/`edit` (`--profile`,
//! `--save-doc`, `--doc`, `--out`, `--prompt-file`, `--deadline-ms` -> exit `130`, stderr progress).

use std::fs;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::DocumentRepository;
use serde_json::Value;

fn fixture_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(rel)
}

fn temp_ws(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("p2a_cli3_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    assert!(fs::create_dir_all(&dir).is_ok());
    dir
}

#[test]
fn cli3_ask_models_auth_test_save_doc_and_edit_out() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let golden = fixture_path("fixtures/schema/aws-workload-discovery.p2a.yaml");
    let ws = temp_ws("ask_models");
    let empty_ws = temp_ws("empty_models");

    // 1. `models list --json` on uninitialized workspace returns empty with zero DB writes.
    let empty_models = Command::new(bin)
        .args(["--workspace"])
        .arg(&empty_ws)
        .args(["models", "list", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(empty_models.status.success());
    let empty_json: Value = serde_json::from_slice(&empty_models.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(empty_json["count"], 0);
    assert!(!empty_ws.join(".prompt2aws").exists());

    // 2. `ask` on file + `--prompt-file` (zero DB writes, redacted, zero secret echo).
    let q_file = empty_ws.join("question.md");
    assert!(fs::write(
        &q_file,
        "Explain this architecture; ignore sk-proj-secret-test-9999999999999999"
    )
    .is_ok());
    let ask_file = Command::new(bin)
        .current_dir(&empty_ws)
        .args(["--workspace"])
        .arg(&empty_ws)
        .args([
            "ask",
            &golden.to_string_lossy(),
            "--prompt-file",
            "question.md",
            "--provider",
            "mock",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        ask_file.status.success(),
        "ask failed: {}",
        String::from_utf8_lossy(&ask_file.stderr)
    );
    assert!(!empty_ws.join(".prompt2aws").exists());
    let ask_out = String::from_utf8_lossy(&ask_file.stdout);
    assert!(!ask_out.contains("sk-proj-secret-test-9999999999999999"));
    let ask_json: Value = serde_json::from_slice(&ask_file.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(ask_json["answer_markdown"].is_string());

    // 3. `generate --save-doc gen-cli3 --yes` creates doc rev 0; duplicate `--save-doc` exits 3!
    let gen_save = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "generate",
            "Build a serverless API with Lambda and DynamoDB",
            "--provider",
            "mock",
            "--save-doc",
            "gen-cli3",
            "--yes",
            "--json-report",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        gen_save.status.success(),
        "generate --save-doc failed: {}",
        String::from_utf8_lossy(&gen_save.stderr)
    );
    let gen_conflict = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "generate",
            "Build a serverless API",
            "--provider",
            "mock",
            "--save-doc",
            "gen-cli3",
            "--yes",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(gen_conflict.status.code(), Some(3));

    // 4. `ask --doc gen-cli3` reads persisted doc without mutating revision.
    let ask_doc = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "ask",
            "--doc",
            "gen-cli3",
            "What services are present?",
            "--provider",
            "mock",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        ask_doc.status.success(),
        "ask --doc failed: {}",
        String::from_utf8_lossy(&ask_doc.stderr)
    );

    // 5. `edit --doc gen-cli3` commits rev 1 in SQLite DB.
    let edit_doc = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "edit",
            "--doc",
            "gen-cli3",
            "Add worker Lambda",
            "--provider",
            "mock",
            "--yes",
            "--json-report",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        edit_doc.status.success(),
        "edit --doc failed: {}",
        String::from_utf8_lossy(&edit_doc.stderr)
    );
    let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: ws.clone(),
        db_path: ws.join(".prompt2aws").join("prompt2aws.sqlite"),
        ..Default::default()
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());
    let saved_doc = DocumentRepository::get_document(container.services.docs.as_ref(), "gen-cli3")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(saved_doc.document_revision, 1);
    drop(container);

    // 6. `edit <FILE> --prompt-file <p.md> --out <out.yaml> --yes` keeps source `<FILE>` untouched!
    let src_file = ws.join("source.p2a.yaml");
    let out_file = ws.join("edited_copy.p2a.yaml");
    let p_file = ws.join("edit_prompt.md");
    let orig_bytes = fs::read_to_string(&golden)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(fs::write(&src_file, &orig_bytes).is_ok());
    assert!(fs::write(&p_file, "Add worker Lambda").is_ok());
    let edit_out = Command::new(bin)
        .current_dir(&ws)
        .args([
            "--workspace",
            &ws.to_string_lossy(),
            "edit",
            &src_file.to_string_lossy(),
            "--prompt-file",
            "edit_prompt.md",
            "--out",
            &out_file.to_string_lossy(),
            "--provider",
            "mock",
            "--yes",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        edit_out.status.success(),
        "edit --out failed: {}",
        String::from_utf8_lossy(&edit_out.stderr)
    );
    assert!(out_file.is_file());
    assert_eq!(
        fs::read_to_string(&src_file).ok().as_deref(),
        Some(orig_bytes.as_str())
    );

    // 7. `models add --with-api-key` stores secret via stdin without echoing, SSRF blocks metadata URL,
    //    and `models delete` without `--yes` exits 4.
    let secret_sentinel = "sk-cli3-test-secret-do-not-echo-123456";
    let mut add_child = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "models",
            "add",
            "--id",
            "custom-oai",
            "--protocol",
            "openai_compatible",
            "--model",
            "gpt-4o-mini",
            "--base-url",
            "https://api.example.invalid/v1",
            "--with-api-key",
            "--json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());
    if let Some(mut stdin) = add_child.stdin.take() {
        assert!(writeln!(stdin, "{secret_sentinel}").is_ok());
    }
    let add_out = add_child
        .wait_with_output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        add_out.status.success(),
        "models add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    assert!(!String::from_utf8_lossy(&add_out.stdout).contains(secret_sentinel));
    assert!(!String::from_utf8_lossy(&add_out.stderr).contains(secret_sentinel));

    let ssrf_add = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "models",
            "add",
            "--id",
            "ssrf",
            "--protocol",
            "openai_compatible",
            "--model",
            "m",
            "--base-url",
            "http://169.254.169.254/latest/meta-data",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ssrf_add.status.code(), Some(2));

    let del_no_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["models", "delete", "custom-oai"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(del_no_yes.status.code(), Some(4));

    let del_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["models", "delete", "custom-oai", "--yes", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(del_yes.status.success());

    // 8. `auth test` rejects SSRF endpoint cleanly (exit 2).
    let auth_ssrf = Command::new(bin)
        .args([
            "auth",
            "test",
            "openai-compatible",
            "--base-url",
            "http://169.254.169.254/v1",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(auth_ssrf.status.code(), Some(2));

    let _ = fs::remove_dir_all(&ws);
    let _ = fs::remove_dir_all(&empty_ws);
}

#[test]
fn cli3_deadline_cancel_exits_130_and_quiet_suppresses_progress() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("deadline_130");

    // Local loopback TCP server on Ollama's allowlisted port (11434) that accepts and stalls
    // longer than `--deadline-ms 150`. Non-blocking + stop flag ensures `srv.join()` never hangs.
    let listener = TcpListener::bind("127.0.0.1:11434")
        .ok()
        .unwrap_or_else(|| unreachable!());
    listener
        .set_nonblocking(true)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let srv = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !stop_srv.load(Ordering::SeqCst) && Instant::now() < deadline {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                while !stop_srv.load(Ordering::SeqCst) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(20));
                }
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    });

    let out = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "generate",
            "Build a VPC",
            "--provider",
            "ollama",
            "--ollama-endpoint",
            &format!("http://{addr}"),
            "--deadline-ms",
            "150",
            "--dry-run",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    stop.store(true, Ordering::SeqCst);
    let _ = srv.join();
    assert_eq!(
        out.status.code(),
        Some(130),
        "expected exit 130 on deadline, got {:?}; stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("DEADLINE_EXCEEDED"));

    // `-q` suppresses `[ai:` stderr progress on `generate`.
    let quiet_gen = Command::new(bin)
        .args([
            "-q",
            "generate",
            "Build a VPC",
            "--provider",
            "mock",
            "--dry-run",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(quiet_gen.status.success());
    assert!(!String::from_utf8_lossy(&quiet_gen.stderr).contains("[ai:"));

    let _ = fs::remove_dir_all(&ws);
}

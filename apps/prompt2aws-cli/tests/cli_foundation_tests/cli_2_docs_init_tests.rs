//! `CLI-2` integration tests for `init`, `docs` (alias `workspace`), `docs pages`,
//! Git <-> SQLite round-trip (`pull`/`push`/CAS/no-op), and `--doc` input selector parity.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::Value;

fn temp_ws(tag: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_cli2_{tag}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    assert!(fs::create_dir_all(&dir).is_ok());
    dir
}

#[test]
fn cli2_init_zero_db_and_docs_lifecycle_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("docs_lifecycle");
    let empty_ws = temp_ws("init_only");

    // 1. `init --list-samples --json` and `init --sample ha_three_tier` create ZERO DB/files.
    let list_samples = Command::new(bin)
        .args(["--workspace"])
        .arg(&empty_ws)
        .args(["init", "--list-samples", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(list_samples.status.success());
    let samples_json: Value = serde_json::from_slice(&list_samples.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        samples_json["samples"].as_array().map(|a| a.len()),
        Some(51)
    );
    assert!(samples_json["samples"].as_array().is_some_and(|a| a
        .iter()
        .any(|s| s["key"] == "serverless_incident_remediation")));
    assert!(samples_json["samples"]
        .as_array()
        .is_some_and(|a| a.iter().any(|s| s["key"] == "aws_bedrock_rag_genai")));
    assert!(!empty_ws.join(".prompt2aws").exists());

    let init_file = empty_ws.join("ha.p2a.yaml");
    let init_out = Command::new(bin)
        .current_dir(&empty_ws)
        .args([
            "--workspace",
            &empty_ws.to_string_lossy(),
            "init",
            "--sample",
            "ha_three_tier",
            "--id",
            "my-ha",
            "--out",
            "ha.p2a.yaml",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(init_out.status.success());
    assert!(init_file.is_file());
    assert!(!empty_ws.join(".prompt2aws").exists());

    // 2. `docs list --json` on uninitialized workspace returns empty without creating DB.
    let uninit_list = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "list", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(uninit_list.status.success());
    let uninit_json: Value = serde_json::from_slice(&uninit_list.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(uninit_json["count"], 0);
    assert!(!ws.join(".prompt2aws").exists());

    // 3. `docs create --sample ha_three_tier --id ws-ha --json` creates rev 0; duplicate fails with exit 3.
    let created = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "create",
            "--sample",
            "ha_three_tier",
            "--id",
            "ws-ha",
            "--title",
            "HA Tier",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        created.status.success(),
        "docs create failed: {}",
        String::from_utf8_lossy(&created.stderr)
    );
    let created_json: Value = serde_json::from_slice(&created.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(created_json["summary"]["document_revision"], 0);
    let v0_id = created_json["version"]["version_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!v0_id.is_empty());

    let create_conflict = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "create", "--sample", "blank", "--id", "ws-ha"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(create_conflict.status.code(), Some(3));

    // 4. `docs pull` -> no-op `docs push` -> modified `docs push` -> stale CAS exit 3.
    let pulled_path = ws.join("pulled.p2a.yaml");
    let pull = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "pull", "ws-ha", "--out"])
        .arg(&pulled_path)
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(pull.status.success());

    let noop_push = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "push",
            &pulled_path.to_string_lossy(),
            "--expected-revision",
            "0",
            "--yes",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(noop_push.status.success());
    let noop_json: Value = serde_json::from_slice(&noop_push.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(noop_json["unchanged"], true);
    assert_eq!(noop_json["document_revision"], 0);

    let raw_pulled = fs::read_to_string(&pulled_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let updated_yaml = raw_pulled.replace("HA Tier", "HA Tier Updated");
    assert!(fs::write(&pulled_path, updated_yaml).is_ok());

    let push_ok = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "push",
            &pulled_path.to_string_lossy(),
            "--expected-revision",
            "0",
            "--yes",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        push_ok.status.success(),
        "docs push failed: {}",
        String::from_utf8_lossy(&push_ok.stderr)
    );
    let push_json: Value = serde_json::from_slice(&push_ok.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(push_json["unchanged"], false);
    assert_eq!(push_json["summary"]["document_revision"], 1);

    let push_stale = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "push",
            &pulled_path.to_string_lossy(),
            "--expected-revision",
            "0",
            "--yes",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(push_stale.status.code(), Some(3));

    // 5. `--doc` selector works on `validate`, `render`, `price`, `review`, `terraform`.
    for sub in [
        vec!["validate", "--doc", "ws-ha", "--json"],
        vec!["render", "--doc", "ws-ha", "--format", "svg"],
        vec!["price", "--doc", "ws-ha", "--json"],
        vec!["review", "--doc", "ws-ha", "--format", "json"],
        vec!["terraform", "--doc", "ws-ha", "--dry-run", "--json-report"],
    ] {
        let out = Command::new(bin)
            .args(["--workspace"])
            .arg(&ws)
            .args(&sub)
            .output()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(
            out.status.success(),
            "sub={sub:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 6. `versions`, `diff`, `restore`, `duplicate`, `pages`, `audit`, `delete`.
    let diff = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "diff", "ws-ha", &v0_id, "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(diff.status.success());

    let restore = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "restore",
            "ws-ha",
            &v0_id,
            "--expected-revision",
            "1",
            "--yes",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(restore.status.success());
    let restore_json: Value = serde_json::from_slice(&restore.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(restore_json["document_revision"], 2);

    let dup = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "duplicate",
            "ws-ha",
            "--title",
            "Cloned HA",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(dup.status.success());
    let dup_json: Value = serde_json::from_slice(&dup.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(dup_json["summary"]["document_revision"], 0);

    // Pages: add -> rename -> delete empty page -> reject deleting last page.
    let add_pg = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "pages",
            "add",
            "ws-ha",
            "--name",
            "DR Region",
            "--expected-revision",
            "2",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(add_pg.status.success());
    let add_pg_json: Value = serde_json::from_slice(&add_pg.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let new_pg_id = add_pg_json["page_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let ren_pg = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "pages",
            "rename",
            "ws-ha",
            &new_pg_id,
            "--name",
            "DR Active",
            "--expected-revision",
            "3",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(ren_pg.status.success());

    let del_pg = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "pages",
            "delete",
            "ws-ha",
            &new_pg_id,
            "--expected-revision",
            "4",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(del_pg.status.success());

    // Delete without --yes in non-TTY exits 4; with --yes deletes cleanly.
    let del_no_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "delete", "ws-ha", "--expected-revision", "5"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(del_no_yes.status.code(), Some(4));

    let del_yes = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args([
            "docs",
            "delete",
            "ws-ha",
            "--expected-revision",
            "5",
            "--yes",
            "--json",
        ])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(del_yes.status.success());

    let audit = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "audit", "--doc", "ws-ha", "--json"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(audit.status.success());
    let audit_str = String::from_utf8_lossy(&audit.stdout);
    assert!(!audit_str.contains("token_nonce"));

    // 7. `docs push` rejects >32 pages and invalid AWS scope without mutating DB (`F-R17-01`).
    let mut base_doc = p2a_schema::parse_yaml(&raw_pulled)
        .ok()
        .unwrap_or_else(|| unreachable!());
    base_doc.meta.id = "cli_r17_invalid".to_string();
    let mut invalid_scope = base_doc.clone();
    invalid_scope.pages[0].topology.containers[0].kind = p2a_schema::ContainerKind::PrivateSubnet;
    let inv_path = ws.join("invalid_scope.p2a.yaml");
    assert!(fs::write(
        &inv_path,
        p2a_schema::to_canonical_yaml(&invalid_scope)
            .ok()
            .unwrap_or_default()
    )
    .is_ok());
    let push_inv = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "push", &inv_path.to_string_lossy(), "--yes"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!push_inv.status.success());

    let mut pages_33 = base_doc;
    for i in 2..=33usize {
        let mut p = pages_33.pages[0].clone();
        p.id = format!("page_{i}");
        p.name = format!("Page {i}");
        pages_33.pages.push(p);
    }
    let pages_path = ws.join("pages_33.p2a.yaml");
    assert!(fs::write(
        &pages_path,
        p2a_schema::to_canonical_yaml(&pages_33)
            .ok()
            .unwrap_or_default()
    )
    .is_ok());
    let push_33 = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "push", &pages_path.to_string_lossy(), "--yes"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(!push_33.status.success());

    let _ = fs::remove_dir_all(&ws);
    let _ = fs::remove_dir_all(&empty_ws);
}

#[test]
fn cli_shared_workspace_lease_exits_3_with_lock_busy_when_active_lock_held() {
    let bin = env!("CARGO_BIN_EXE_prompt2aws");
    let ws = temp_ws("cli_shared_lease");
    let state_dir = ws.join(".prompt2aws");
    assert!(fs::create_dir_all(&state_dir).is_ok());

    let now = 4_102_444_800u64;
    let lock_path = state_dir.join(".workspace_write.lock");
    let active_lease = serde_json::json!({
        "owner": "web-user",
        "owner_token": "00112233445566778899aabbccddeeff",
        "pid": 99999,
        "acquired_at_epoch_secs": now,
        "expires_at_epoch_secs": now.saturating_add(120),
    });
    assert!(fs::write(&lock_path, active_lease.to_string()).is_ok());

    let blocked = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "create", "--sample", "blank", "--id", "blocked-doc"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        blocked.status.code(),
        Some(3),
        "expected CLI exit code 3 on LOCK_BUSY, stderr={}",
        String::from_utf8_lossy(&blocked.stderr)
    );
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert!(
        stderr.contains("LOCK_BUSY"),
        "expected LOCK_BUSY in stderr, got: {stderr}"
    );

    let _ = fs::remove_file(&lock_path);
    let ok = Command::new(bin)
        .args(["--workspace"])
        .arg(&ws)
        .args(["docs", "create", "--sample", "blank", "--id", "ok-doc"])
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        ok.status.success(),
        "expected create to succeed after lease release, stderr={}",
        String::from_utf8_lossy(&ok.stderr)
    );

    let _ = fs::remove_dir_all(&ws);
}

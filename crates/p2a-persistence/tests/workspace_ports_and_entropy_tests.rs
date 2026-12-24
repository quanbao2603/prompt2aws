//! Integration tests for:
//! - `WorkspaceFileReadPort` (`WorkspaceFileReader` + `WorkspaceProjectStore`)
//! - `WorkspaceWaiverPort` (`WorkspaceWaiverRepo`)
//! - `WorkspaceRuntimeDescriptorPort` (`WorkspaceRuntimeDescriptorStore`)
//! - `EntropySourcePort` DIP injection & CSPRNG hard-fail across lock/FS stores
//! - Narrow `SqliteDbHandle`-backed sub-repos (`SqliteDocumentRepo`, `SqliteWatermarkRepo`, etc.)

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use p2a_persistence::{
    persistence_error_codes, FileWorkspaceLeaseManager, InMemoryWorkspaceLeaseManager,
    SqliteDbHandle, SqliteDocumentRepo, SqliteProposalRepo, SqliteRepository, SqliteWatermarkRepo,
    WorkspaceFileReader, WorkspaceProjectStore, WorkspaceRuntimeDescriptorStore,
    WorkspaceWaiverRepo, WorkspaceWriteLock,
};
use p2a_ports::{
    port_error_codes, DocumentReadPort, DocumentWritePort, EntropySourcePort, PortError,
    PortErrorCategory, ProposalQueryFilter, ProposalQueryPort, WorkspaceFileReadPort,
    WorkspaceLeasePort, WorkspaceRuntimeDescriptor, WorkspaceRuntimeDescriptorPort,
    WorkspaceWaiverPort, WorkspaceWaiverRecord, WorkspaceWatermarkPort,
};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!(
        "p2a_ws_ports_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

struct DeterministicEntropy(AtomicU8);

impl DeterministicEntropy {
    fn new(seed: u8) -> Self {
        Self(AtomicU8::new(seed))
    }
}

impl EntropySourcePort for DeterministicEntropy {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        for slot in dest.iter_mut() {
            *slot = self.0.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        let mut buf = [0u8; 16];
        self.fill_bytes(&mut buf)?;
        Ok(buf)
    }
}

struct FailingEntropy;

impl EntropySourcePort for FailingEntropy {
    fn fill_bytes(&self, _dest: &mut [u8]) -> Result<(), PortError> {
        Err(PortError::csprng_unavailable("simulated csprng outage"))
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        Err(PortError::csprng_unavailable("simulated csprng outage"))
    }
}

#[test]
fn workspace_file_reader_enforces_bounds_traversal_utf8_and_symlinks() -> TestResult {
    let root = temp_dir("file_reader");
    let reader = WorkspaceFileReader::new(&root);

    // Absent root: exists=false, read=NotFound.
    assert!(!reader.exists_no_symlink(".prompt2aws/mcp-policy.yaml")?);
    let missing_root_err = reader
        .read_bounded_rel_file("policy.yaml", 1024)
        .err()
        .ok_or("expected NotFound when root absent")?;
    assert_eq!(missing_root_err.category, PortErrorCategory::NotFound);

    fs::create_dir_all(root.join(".prompt2aws"))?;
    fs::write(root.join(".prompt2aws/mcp-policy.yaml"), "version: 1\n")?;
    fs::write(root.join("big.txt"), "x".repeat(300))?;
    fs::write(root.join("bad_utf8.bin"), [0xffu8, 0xfe, 0x00])?;

    let port: &dyn WorkspaceFileReadPort = &reader;
    assert!(port.exists_no_symlink(".prompt2aws/mcp-policy.yaml")?);
    assert!(!port.exists_no_symlink(".prompt2aws")?); // directory is not a regular file
    assert!(!port.exists_no_symlink("missing.yaml")?);
    assert_eq!(
        port.read_bounded_rel_file(".prompt2aws/mcp-policy.yaml", 1024)?,
        "version: 1\n"
    );

    // Traversal and absolute paths rejected fail-closed.
    for bad in [
        "../escape.txt",
        ".prompt2aws/../../escape",
        "/etc/passwd",
        "C:\\x.txt",
    ] {
        assert_eq!(
            port.exists_no_symlink(bad).err().map(|e| e.category),
            Some(PortErrorCategory::PolicyDenied)
        );
        assert_eq!(
            port.read_bounded_rel_file(bad, 1024)
                .err()
                .map(|e| e.category),
            Some(PortErrorCategory::PolicyDenied)
        );
    }

    // Size limit & UTF-8 enforcement.
    assert_eq!(
        port.read_bounded_rel_file("big.txt", 128)
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::SizeLimit)
    );
    assert_eq!(
        port.read_bounded_rel_file("bad_utf8.bin", 128)
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::InvalidInput)
    );

    // WorkspaceProjectStore also implements WorkspaceFileReadPort identically.
    let store = WorkspaceProjectStore::new(&root)?;
    assert_eq!(
        store.read_bounded_rel_file(".prompt2aws/mcp-policy.yaml", 1024)?,
        "version: 1\n"
    );

    // Symlink check when OS allows symlinks.
    let outside = temp_dir("file_reader_outside");
    fs::create_dir_all(&outside)?;
    fs::write(outside.join("secret.yaml"), "top-secret")?;
    #[cfg(unix)]
    let sym = std::os::unix::fs::symlink(outside.join("secret.yaml"), root.join("sym.yaml"));
    #[cfg(windows)]
    let sym =
        std::os::windows::fs::symlink_file(outside.join("secret.yaml"), root.join("sym.yaml"));
    if sym.is_ok() {
        assert_eq!(
            port.exists_no_symlink("sym.yaml").err().map(|e| e.category),
            Some(PortErrorCategory::PolicyDenied)
        );
        assert_eq!(
            port.read_bounded_rel_file("sym.yaml", 1024)
                .err()
                .map(|e| e.category),
            Some(PortErrorCategory::PolicyDenied)
        );
    }

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
    Ok(())
}

#[test]
fn workspace_waiver_repo_persists_redacts_and_validates_yaml_and_json() -> TestResult {
    let root = temp_dir("waivers");
    fs::create_dir_all(&root)?;
    let repo = WorkspaceWaiverRepo::new(&root, Arc::new(DeterministicEntropy::new(1)));
    let port: &dyn WorkspaceWaiverPort = &repo;

    // Missing waiver file -> (false, [])
    let (existed, empty) = port.load_waivers(".prompt2aws/waivers.yaml")?;
    assert!(!existed);
    assert!(empty.is_empty());

    let waivers = vec![WorkspaceWaiverRecord {
        waiver_id: "wvr-1".to_string(),
        finding_id: "SEC-001".to_string(),
        reason: "Temporary dev exception; leaked AKIAIOSFODNN7EXAMPLE scrubbed".to_string(),
        owner: "secops".to_string(),
        created_at_epoch_secs: 1_700_000_000,
        expires_at_epoch_secs: 1_700_086_400,
        approved_by: "reviewer".to_string(),
        source_revision: 3,
    }];
    port.save_waivers_atomic(".prompt2aws/waivers.yaml", &waivers)?;

    let (loaded_exists, loaded) = port.load_waivers(".prompt2aws/waivers.yaml")?;
    assert!(loaded_exists);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].waiver_id, "wvr-1");
    assert!(!loaded[0].reason.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(loaded[0].reason.contains("[REDACTED]"));

    // JSON format round-trip.
    port.save_waivers_atomic(".prompt2aws/waivers.json", &waivers)?;
    let (json_exists, json_loaded) = port.load_waivers(".prompt2aws/waivers.json")?;
    assert!(json_exists);
    assert_eq!(json_loaded, loaded);

    // Reject duplicate keys, wrong extension, expired <= created, traversal, and CSPRNG failure.
    fs::write(
        root.join(".prompt2aws/dup.yaml"),
        "schema_version: 1\nschema_version: 1\nwaivers: []\n",
    )?;
    assert_eq!(
        port.load_waivers(".prompt2aws/dup.yaml")
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::InvalidInput)
    );
    assert_eq!(
        port.load_waivers("waivers.txt").err().map(|e| e.category),
        Some(PortErrorCategory::InvalidInput)
    );
    assert_eq!(
        port.save_waivers_atomic("../outside.yaml", &waivers)
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::PolicyDenied)
    );

    let bad_expiry = vec![WorkspaceWaiverRecord {
        waiver_id: "wvr-bad".to_string(),
        finding_id: "SEC-002".to_string(),
        reason: "invalid".to_string(),
        owner: "secops".to_string(),
        created_at_epoch_secs: 2_000,
        expires_at_epoch_secs: 2_000,
        approved_by: "reviewer".to_string(),
        source_revision: 0,
    }];
    assert_eq!(
        port.save_waivers_atomic(".prompt2aws/waivers.yaml", &bad_expiry)
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::InvalidInput)
    );

    let fail_repo = WorkspaceWaiverRepo::new(&root, Arc::new(FailingEntropy));
    let csprng_err = fail_repo
        .save_waivers_atomic(".prompt2aws/fail.yaml", &waivers)
        .err()
        .ok_or("expected CSPRNG failure")?;
    assert_eq!(csprng_err.code, port_error_codes::CSPRNG_UNAVAILABLE);

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn workspace_runtime_descriptor_store_validates_writes_reads_and_cleans_by_owner() -> TestResult {
    let root = temp_dir("runtime_desc");
    fs::create_dir_all(&root)?;
    let store =
        WorkspaceRuntimeDescriptorStore::new(&root, Arc::new(DeterministicEntropy::new(10)));
    let port: &dyn WorkspaceRuntimeDescriptorPort = &store;

    assert!(port.read_descriptor()?.is_none());

    let desc_a = WorkspaceRuntimeDescriptor {
        schema_version: 1,
        workspace_id: "a".repeat(64),
        pid: 4242,
        instance_id: "srv_4242_alpha".to_string(),
        host: "127.0.0.1".to_string(),
        port: 43123,
        web_url: "http://127.0.0.1:43123".to_string(),
        mcp_http_enabled: false,
        started_at_epoch_secs: 1_700_000_000,
    };
    port.write_descriptor(&desc_a)?;
    assert_eq!(port.read_descriptor()?.as_ref(), Some(&desc_a));

    // Cleanup with a non-matching instance_id MUST preserve the existing descriptor.
    port.cleanup_descriptor("srv_9999_other")?;
    assert_eq!(port.read_descriptor()?.as_ref(), Some(&desc_a));

    // Cleanup with the matching instance_id deletes it.
    port.cleanup_descriptor("srv_4242_alpha")?;
    assert!(port.read_descriptor()?.is_none());

    // Reject non-loopback host & forged secret fields on read.
    let mut non_loopback = desc_a.clone();
    non_loopback.host = "0.0.0.0".to_string();
    non_loopback.web_url = "http://0.0.0.0:43123".to_string();
    assert_eq!(
        port.write_descriptor(&non_loopback)
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::PolicyDenied)
    );

    fs::create_dir_all(root.join(".prompt2aws"))?;
    fs::write(
        root.join(".prompt2aws/server-runtime.json"),
        format!(
            "{{\"schema_version\":1,\"workspace_id\":\"{}\",\"pid\":1,\"instance_id\":\"srv_1\",\"host\":\"127.0.0.1\",\"port\":8080,\"web_url\":\"http://127.0.0.1:8080\",\"session_token\":\"leak\",\"started_at_epoch_secs\":1}}",
            "b".repeat(64)
        ),
    )?;
    assert_eq!(
        port.read_descriptor().err().map(|e| e.category),
        Some(PortErrorCategory::InvalidInput)
    );

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn persistence_fs_and_locks_use_injected_entropy_source_and_hard_fail_on_outage() -> TestResult {
    let root = temp_dir("entropy_dip");
    let lock_path = root.join(".workspace_write.lock");

    // Failing entropy hard-fails lock & atomic FS operations.
    let failing_fs = WorkspaceProjectStore::with_entropy(&root, Arc::new(FailingEntropy))?;
    let fs_err = failing_fs
        .write_bytes_atomic(Path::new("doc.yaml"), b"hello")
        .err()
        .ok_or("expected FS staging CSPRNG failure")?;
    assert_eq!(fs_err.code(), persistence_error_codes::CSPRNG_UNAVAILABLE);

    let lock_err =
        WorkspaceWriteLock::acquire_with_entropy(&lock_path, "cli", 1_000, 60, &FailingEntropy)
            .err()
            .ok_or("expected WorkspaceWriteLock CSPRNG failure")?;
    assert_eq!(lock_err.code(), persistence_error_codes::CSPRNG_UNAVAILABLE);

    let file_mgr_fail =
        FileWorkspaceLeaseManager::with_entropy(lock_path.clone(), Arc::new(FailingEntropy));
    let mgr_err = file_mgr_fail
        .try_acquire_write_lease("cli", 1_000, 60)
        .err()
        .ok_or("expected FileWorkspaceLeaseManager CSPRNG failure")?;
    assert_eq!(mgr_err.code, port_error_codes::CSPRNG_UNAVAILABLE);

    let mem_mgr_fail = InMemoryWorkspaceLeaseManager::with_entropy(Arc::new(FailingEntropy));
    let mem_err = mem_mgr_fail
        .try_acquire_write_lease("cli", 1_000, 60)
        .err()
        .ok_or("expected InMemoryWorkspaceLeaseManager CSPRNG failure")?;
    assert_eq!(mem_err.code, port_error_codes::CSPRNG_UNAVAILABLE);

    // Deterministic entropy yields deterministic 16-byte hex owner tokens.
    let det_mgr =
        InMemoryWorkspaceLeaseManager::with_entropy(Arc::new(DeterministicEntropy::new(0x10)));
    let guard = det_mgr.try_acquire_write_lease("cli", 1_000, 60)?;
    assert_eq!(guard.info().owner_token, "101112131415161718191a1b1c1d1e1f");
    drop(guard);

    let det_file_mgr = FileWorkspaceLeaseManager::with_entropy(
        lock_path,
        Arc::new(DeterministicEntropy::new(0x20)),
    );
    let file_guard = det_file_mgr.try_acquire_write_lease("cli", 1_000, 60)?;
    assert_eq!(
        file_guard.info().owner_token,
        "202122232425262728292a2b2c2d2e2f"
    );
    drop(file_guard);

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn narrow_sqlite_sub_repos_share_single_db_handle_and_watermark() -> TestResult {
    let handle = SqliteDbHandle::open_in_memory()?;
    let docs = SqliteDocumentRepo::new(handle.clone());
    let proposals = SqliteProposalRepo::new(handle.clone());
    let watermark = SqliteWatermarkRepo::new(handle.clone());
    let composite = SqliteRepository::from_handle(handle);

    let (_, epoch_before) = watermark.workspace_change_watermark()?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let doc_id = doc.meta.id.clone();

    let docs_write: &dyn DocumentWritePort = &docs;
    docs_write.commit_atomic(&doc, None, None, None, None)?;
    let (_, epoch_after) = watermark.workspace_change_watermark()?;
    assert!(epoch_after > epoch_before);

    // Same document visible via narrow repo AND composite handle.
    assert!(docs.get_document(&doc_id)?.is_some());
    assert!(composite.get_document(&doc_id)?.is_some());

    let (items, _) = proposals.query_proposals_paged(&ProposalQueryFilter {
        document_id: Some(doc_id),
        limit: 10,
        ..Default::default()
    })?;
    assert!(items.is_empty());
    Ok(())
}

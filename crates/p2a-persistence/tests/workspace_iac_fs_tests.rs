//! Security & atomicity tests for `WorkspaceIacReader` / `WorkspaceIacWriter` (`WL-5` / 5C, `ADR-023`).

use std::fs;

use p2a_persistence::WorkspaceProjectStore;
use p2a_ports::{
    PortErrorCategory, WorkspaceIacReader, WorkspaceIacWriter, MAX_IAC_DIR_DEPTH,
    MAX_IAC_FILE_BYTES,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn make_temp_dir(name: &str) -> std::path::PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!("p2a_iac_fs_{name}_{nanos}"));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn workspace_iac_list_read_traversal_extension_size_and_redaction() -> TestResult {
    let root = make_temp_dir("security");
    let store = WorkspaceProjectStore::new(&root)?;

    // Seed allowlisted, non-allowlisted, hidden, deep, and oversized files.
    fs::create_dir_all(root.join("infra/sub"))?;
    fs::create_dir_all(root.join(".git"))?;
    fs::write(
        root.join("infra/main.tf"),
        "# key AKIAIOSFODNN7EXAMPLE\nresource \"aws_s3_bucket\" \"logs\" { bucket = \"demo\" }\n",
    )?;
    fs::write(root.join("infra/sub/vars.tfvars"), "env = \"prod\"\n")?;
    fs::write(root.join("notes.txt"), "plain text should be ignored")?;
    fs::write(root.join(".git/config.json"), "{}")?;

    let deep = root.join("a/b/c/d/e/f/g");
    fs::create_dir_all(&deep)?;
    fs::write(
        deep.join("too_deep.tf"),
        "resource \"aws_s3_bucket\" \"x\" {}",
    )?;

    let big = "a".repeat(MAX_IAC_FILE_BYTES + 1);
    fs::write(root.join("oversized.tf"), big)?;

    // Listing keeps only allowlisted depth <= MAX_IAC_DIR_DEPTH and <= 512 KiB.
    let listed = store.list_iac_files(200, MAX_IAC_DIR_DEPTH)?;
    let paths: Vec<&str> = listed.iter().map(|e| e.rel_path.as_str()).collect();
    assert_eq!(paths, vec!["infra/main.tf", "infra/sub/vars.tfvars"]);

    // Reading redacts secrets.
    let read_main = store.read_bounded_iac_file("infra/main.tf", MAX_IAC_FILE_BYTES)?;
    assert!(!read_main.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(read_main.contains("aws_s3_bucket"));

    // Traversal, absolute path, hidden dir, .txt extension, and > 512 KiB all fail cleanly.
    for bad in [
        "../outside.tf",
        "infra/../../outside.tf",
        "/etc/passwd.tf",
        ".git/config.json",
        "C:\\temp\\bad.tf",
    ] {
        let err = store
            .read_bounded_iac_file(bad, MAX_IAC_FILE_BYTES)
            .err()
            .ok_or("expected traversal rejection")?;
        assert_eq!(err.category, PortErrorCategory::PolicyDenied, "path={bad}");
    }

    let bad_ext = store
        .read_bounded_iac_file("notes.txt", MAX_IAC_FILE_BYTES)
        .err()
        .ok_or("expected extension rejection")?;
    assert_eq!(bad_ext.category, PortErrorCategory::InvalidInput);

    let too_big = store
        .read_bounded_iac_file("oversized.tf", MAX_IAC_FILE_BYTES)
        .err()
        .ok_or("expected size limit rejection")?;
    assert_eq!(too_big.category, PortErrorCategory::SizeLimit);

    // Symlink escape test when OS permissions permit symlink creation.
    let outside = make_temp_dir("outside");
    fs::create_dir_all(&outside)?;
    fs::write(outside.join("secret.tf"), "secret")?;
    #[cfg(unix)]
    let sym_res = std::os::unix::fs::symlink(outside.join("secret.tf"), root.join("link.tf"));
    #[cfg(windows)]
    let sym_res =
        std::os::windows::fs::symlink_file(outside.join("secret.tf"), root.join("link.tf"));
    if sym_res.is_ok() {
        let listed_after = store.list_iac_files(200, MAX_IAC_DIR_DEPTH)?;
        assert!(!listed_after.iter().any(|e| e.rel_path == "link.tf"));
        let sym_err = store
            .read_bounded_iac_file("link.tf", MAX_IAC_FILE_BYTES)
            .err()
            .ok_or("expected symlink rejection")?;
        assert_eq!(sym_err.category, PortErrorCategory::PolicyDenied);
    }

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
    Ok(())
}

#[test]
fn write_iac_files_atomic_rolls_back_on_validation_failure() -> TestResult {
    let root = make_temp_dir("atomic");
    let store = WorkspaceProjectStore::new(&root)?;
    store.write_iac_files_atomic(&[("main.tf".to_string(), "initial = true\n".to_string())])?;

    // Second file fails extension validation -> first file remains untouched.
    let err = store
        .write_iac_files_atomic(&[
            ("main.tf".to_string(), "updated = true\n".to_string()),
            ("bad.txt".to_string(), "nope".to_string()),
        ])
        .err()
        .ok_or("expected batch validation failure")?;
    assert_eq!(err.category, PortErrorCategory::InvalidInput);
    assert_eq!(
        store.read_bounded_iac_file("main.tf", MAX_IAC_FILE_BYTES)?,
        "initial = true\n"
    );

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn write_iac_files_atomic_rejects_duplicate_paths_without_modifying_disk() -> TestResult {
    let root = make_temp_dir("dup_paths");
    let store = WorkspaceProjectStore::new(&root)?;
    store.write_iac_files_atomic(&[("main.tf".to_string(), "initial = true\n".to_string())])?;

    let err = store
        .write_iac_files_atomic(&[
            ("main.tf".to_string(), "one = true\n".to_string()),
            ("./main.tf".to_string(), "two = true\n".to_string()),
        ])
        .err()
        .ok_or("expected duplicate target path rejection")?;
    assert_eq!(err.category, PortErrorCategory::InvalidInput);
    assert_eq!(
        store.read_bounded_iac_file("main.tf", MAX_IAC_FILE_BYTES)?,
        "initial = true\n"
    );

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

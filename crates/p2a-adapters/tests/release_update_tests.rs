//! Offline contract tests for `release_update` (`v0.2.0`): SemVer parsing/comparison,
//! `.zip` & `.tar.gz` extraction + traversal/symlink guards, SHA-256 verification,
//! loopback HTTP mock release server check/cache/apply/rollback, and staging cleanup.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use p2a_adapters::release_update::archive::extract_release_binaries;
use p2a_adapters::release_update::github::{
    is_newer_version, parse_semver, parse_sha256sums_for_asset, validate_release_repo,
    verify_sha256_bytes,
};
use p2a_adapters::release_update::swap::{
    cleanup_stale_staging_dirs, detect_can_self_update, has_rollback_backup,
    stage_and_swap_binaries,
};
use p2a_adapters::GithubReleaseUpdateAdapter;
use p2a_ports::{
    FixedClock, NeverCancelled, ReleaseApplyRequest, ReleaseCheckRequest, ReleaseUpdatePort,
};
use p2a_security::OutboundNetPolicy;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type TestResult = Result<(), Box<dyn std::error::Error>>;
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn fresh_dir(tag: &str) -> std::io::Result<PathBuf> {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("p2a_rel_upd_{tag}_{}_{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

fn build_zip(entries: &[(&str, &[u8])]) -> std::io::Result<Vec<u8>> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, opts)?;
            writer.write_all(data)?;
        }
        writer.finish()?;
    }
    Ok(cursor.into_inner())
}

fn tar_header(name: &str, size: usize, typeflag: u8) -> [u8; 512] {
    let mut hdr = [0u8; 512];
    let nb = name.as_bytes();
    let n = nb.len().min(100);
    hdr[..n].copy_from_slice(&nb[..n]);
    let mode = b"0000755\0";
    hdr[100..108].copy_from_slice(mode);
    let uid = b"0000000\0";
    hdr[108..116].copy_from_slice(uid);
    hdr[116..124].copy_from_slice(uid);
    let sz = format!("{size:011o}\0");
    hdr[124..136].copy_from_slice(sz.as_bytes());
    let mtime = b"00000000000\0";
    hdr[136..148].copy_from_slice(mtime);
    hdr[156] = typeflag;
    hdr[257..263].copy_from_slice(b"ustar\0");
    hdr[263..265].copy_from_slice(b"00");
    let sum: u32 = hdr.iter().map(|&b| u32::from(b)).sum();
    let chk = format!("{sum:06o}\0 ");
    hdr[148..156].copy_from_slice(chk.as_bytes());
    hdr
}

fn build_tar_gz(entries: &[(&str, &[u8])]) -> std::io::Result<Vec<u8>> {
    let mut tar_buf = Vec::new();
    for (name, data) in entries {
        tar_buf.extend_from_slice(&tar_header(name, data.len(), b'0'));
        tar_buf.extend_from_slice(data);
        let pad = (512 - (data.len() % 512)) % 512;
        tar_buf.extend(std::iter::repeat_n(0u8, pad));
    }
    tar_buf.extend(std::iter::repeat_n(0u8, 1024));
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&tar_buf)?;
    enc.finish()
}

#[test]
fn semver_parsing_comparison_repo_and_sha256_validation() {
    assert_eq!(
        parse_semver("v0.1.0").map(|v| (v.major, v.minor, v.patch)),
        Some((0, 1, 0))
    );
    assert_eq!(
        parse_semver("0.2.0-rc.1").and_then(|v| v.prerelease),
        Some("rc.1".to_string())
    );
    assert!(parse_semver("invalid").is_none());
    assert!(!is_newer_version("0.1.0", "v0.1.0"));
    assert!(is_newer_version("0.1.0", "v0.2.0"));
    assert!(is_newer_version("0.2.0-rc.1", "v0.2.0"));
    assert!(!is_newer_version("0.2.0", "v0.2.0-rc.1"));
    assert!(!is_newer_version("0.2.1", "v0.2.0"));

    assert!(validate_release_repo("quanbao2603/prompt2aws").is_ok());
    assert!(validate_release_repo("../evil").is_err());
    assert!(validate_release_repo("https://github.com/a/b").is_err());

    let sums = format!(
        "{}  prompt2aws-x86_64-pc-windows-msvc.zip\n",
        "a".repeat(64)
    );
    assert_eq!(
        parse_sha256sums_for_asset(&sums, "prompt2aws-x86_64-pc-windows-msvc.zip").ok(),
        Some("a".repeat(64))
    );
    assert!(parse_sha256sums_for_asset(&sums, "missing.zip").is_err());

    let payload = b"hello-binary";
    let digest = sha256_hex(payload);
    assert_eq!(verify_sha256_bytes(payload, &digest).ok(), Some(digest));
    assert!(verify_sha256_bytes(payload, &"0".repeat(64)).is_err());
}

#[test]
fn archive_extraction_allowlists_binaries_and_blocks_traversal_and_symlinks() -> TestResult {
    let zip_bytes = build_zip(&[
        ("prompt2aws-x86_64-pc-windows-msvc/prompt2aws.exe", b"bin1"),
        (
            "prompt2aws-x86_64-pc-windows-msvc/prompt2aws-server.exe",
            b"bin2",
        ),
        (
            "prompt2aws-x86_64-pc-windows-msvc/prompt2aws-mcp.exe",
            b"bin3",
        ),
        ("prompt2aws-x86_64-pc-windows-msvc/README.md", b"ignored"),
        ("../escape.exe", b"bad"),
    ])?;
    let extracted = extract_release_binaries(&zip_bytes, "zip", ".exe")?;
    assert_eq!(extracted.len(), 3);
    assert_eq!(
        extracted.get("prompt2aws.exe").map(Vec::as_slice),
        Some(b"bin1".as_slice())
    );
    assert_eq!(
        extracted.get("prompt2aws-server.exe").map(Vec::as_slice),
        Some(b"bin2".as_slice())
    );
    assert_eq!(
        extracted.get("prompt2aws-mcp.exe").map(Vec::as_slice),
        Some(b"bin3".as_slice())
    );

    let tar_bytes = build_tar_gz(&[
        ("prompt2aws-x86_64-unknown-linux-gnu/prompt2aws", b"lin1"),
        (
            "prompt2aws-x86_64-unknown-linux-gnu/prompt2aws-server",
            b"lin2",
        ),
        (
            "prompt2aws-x86_64-unknown-linux-gnu/prompt2aws-mcp",
            b"lin3",
        ),
    ])?;
    let extracted_tar = extract_release_binaries(&tar_bytes, "tar.gz", "")?;
    assert_eq!(extracted_tar.len(), 3);

    // Symlink entry (typeflag '2') must be rejected.
    let mut symlink_tar = Vec::new();
    symlink_tar.extend_from_slice(&tar_header("prompt2aws/prompt2aws", 0, b'2'));
    symlink_tar.extend(std::iter::repeat_n(0u8, 1024));
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&symlink_tar)?;
    let symlink_gz = enc.finish()?;
    assert!(extract_release_binaries(&symlink_gz, "tar.gz", "").is_err());

    Ok(())
}

#[test]
fn atomic_swap_rollback_and_stale_staging_cleanup() -> TestResult {
    let dir = fresh_dir("swap")?;
    std::fs::write(dir.join("prompt2aws.exe"), b"old-cli")?;
    std::fs::write(dir.join("prompt2aws-server.exe"), b"old-srv")?;
    std::fs::write(dir.join("prompt2aws-mcp.exe"), b"old-mcp")?;
    let stale = dir.join(".p2a-update-stage-999-1");
    std::fs::create_dir_all(&stale)?;
    let stale_tmp = dir.join("prompt2aws.exe.rollback-tmp");
    std::fs::write(&stale_tmp, b"tmp")?;
    cleanup_stale_staging_dirs(&dir);
    assert!(!stale.exists());
    assert!(!stale_tmp.exists());

    let (can_update, _) = detect_can_self_update(&dir);
    assert!(can_update);
    assert!(!has_rollback_backup(&dir, ".exe"));

    let mut new_bins = std::collections::BTreeMap::new();
    new_bins.insert("prompt2aws.exe".to_string(), b"new-cli".to_vec());
    new_bins.insert("prompt2aws-server.exe".to_string(), b"new-srv".to_vec());
    new_bins.insert("prompt2aws-mcp.exe".to_string(), b"new-mcp".to_vec());
    let swapped = stage_and_swap_binaries(&dir, &new_bins)?;
    assert_eq!(swapped.len(), 3);
    assert_eq!(std::fs::read(dir.join("prompt2aws.exe"))?, b"new-cli");
    assert_eq!(std::fs::read(dir.join("prompt2aws.exe.prev"))?, b"old-cli");
    assert!(has_rollback_backup(&dir, ".exe"));

    let restored = p2a_adapters::release_update::swap::rollback_swapped_binaries(&dir, ".exe")?;
    assert_eq!(restored.len(), 3);
    assert_eq!(std::fs::read(dir.join("prompt2aws.exe"))?, b"old-cli");
    assert_eq!(
        std::fs::read(dir.join("prompt2aws-server.exe"))?,
        b"old-srv"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn github_adapter_loopback_check_cache_apply_and_rollback() -> TestResult {
    let (target, archive_ext, bin_ext) =
        p2a_adapters::release_update::github::current_release_target();
    let bin_cli = format!("prompt2aws{bin_ext}");
    let bin_srv = format!("prompt2aws-server{bin_ext}");
    let bin_mcp = format!("prompt2aws-mcp{bin_ext}");
    let archive_name = format!("prompt2aws-{target}.{archive_ext}");

    let archive_bytes = if archive_ext == "zip" {
        build_zip(&[
            (&format!("prompt2aws-{target}/{bin_cli}"), b"new-cli-bytes"),
            (&format!("prompt2aws-{target}/{bin_srv}"), b"new-srv-bytes"),
            (&format!("prompt2aws-{target}/{bin_mcp}"), b"new-mcp-bytes"),
        ])?
    } else {
        build_tar_gz(&[
            (&format!("prompt2aws-{target}/{bin_cli}"), b"new-cli-bytes"),
            (&format!("prompt2aws-{target}/{bin_srv}"), b"new-srv-bytes"),
            (&format!("prompt2aws-{target}/{bin_mcp}"), b"new-mcp-bytes"),
        ])?
    };
    let archive_sha = sha256_hex(&archive_bytes);
    let sums_body = format!("{archive_sha}  {archive_name}\n");

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let base = format!("http://127.0.0.1:{port}");

    let release_json = serde_json::json!({
        "tag_name": "v0.2.0",
        "html_url": "https://github.com/quanbao2603/prompt2aws/releases/tag/v0.2.0",
        "body": "Self-update test release",
        "published_at": "2026-12-24T00:00:00Z",
        "draft": false,
        "prerelease": false,
        "assets": [
            { "name": archive_name, "browser_download_url": format!("{base}/assets/{archive_name}") },
            { "name": "SHA256SUMS.txt", "browser_download_url": format!("{base}/assets/SHA256SUMS.txt") }
        ]
    })
    .to_string();
    let archive_for_srv = archive_bytes.clone();
    let sums_for_srv = sums_body.clone();
    let arch_url_path = format!("/assets/{archive_name}");

    let srv = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut req_buf = [0u8; 2048];
            let n = sock.read(&mut req_buf).await.unwrap_or(0);
            let req_line = String::from_utf8_lossy(&req_buf[..n]);
            let path = req_line
                .lines()
                .next()
                .unwrap_or("")
                .split_whitespace()
                .nth(1)
                .unwrap_or("");
            let (status, ctype, body): (&str, &str, Vec<u8>) =
                if path.starts_with("/repos/") && path.ends_with("/releases/latest") {
                    (
                        "200 OK",
                        "application/json",
                        release_json.as_bytes().to_vec(),
                    )
                } else if path == "/assets/SHA256SUMS.txt" {
                    ("200 OK", "text/plain", sums_for_srv.as_bytes().to_vec())
                } else if path == arch_url_path {
                    (
                        "200 OK",
                        "application/octet-stream",
                        archive_for_srv.clone(),
                    )
                } else {
                    ("404 Not Found", "text/plain", b"not found".to_vec())
                };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.write_all(&body).await;
            let _ = sock.flush().await;
        }
    });

    let dir = fresh_dir("wire")?;
    std::fs::write(dir.join(&bin_cli), b"orig-cli")?;
    std::fs::write(dir.join(&bin_srv), b"orig-srv")?;
    std::fs::write(dir.join(&bin_mcp), b"orig-mcp")?;

    let policy = Arc::new(RwLock::new(Some(OutboundNetPolicy::for_loopback_test(
        port,
    ))));
    let clock = Arc::new(FixedClock::at_epoch_secs(1_700_000_100));
    let adapter = Arc::new(GithubReleaseUpdateAdapter::with_api_base_url(
        "0.1.0",
        Some(dir.clone()),
        base,
        clock,
        policy,
    ));

    let adapter_check = Arc::clone(&adapter);
    let checked = tokio::task::spawn_blocking(move || {
        adapter_check.check_latest(
            &ReleaseCheckRequest {
                force: false,
                repo_override: None,
            },
            &NeverCancelled,
        )
    })
    .await??;
    assert!(checked.update_available);
    assert_eq!(checked.latest_version.as_deref(), Some("v0.2.0"));
    assert!(checked.can_self_update);

    let adapter_apply = Arc::clone(&adapter);
    let applied = tokio::task::spawn_blocking(move || {
        adapter_apply.apply_update(
            &ReleaseApplyRequest {
                target_version: None,
                force: false,
                repo_override: None,
            },
            &NeverCancelled,
        )
    })
    .await??;
    assert_eq!(applied.installed_version, "v0.2.0");
    assert_eq!(std::fs::read(dir.join(&bin_cli))?, b"new-cli-bytes");
    assert_eq!(std::fs::read(dir.join(&bin_srv))?, b"new-srv-bytes");
    assert_eq!(std::fs::read(dir.join(&bin_mcp))?, b"new-mcp-bytes");
    assert!(applied.rollback_available);

    let adapter_rollback = Arc::clone(&adapter);
    let rolled = tokio::task::spawn_blocking(move || adapter_rollback.rollback_update()).await??;
    assert_eq!(rolled.restored_binaries.len(), 3);
    assert_eq!(std::fs::read(dir.join(&bin_cli))?, b"orig-cli");
    assert_eq!(std::fs::read(dir.join(&bin_srv))?, b"orig-srv");
    assert_eq!(std::fs::read(dir.join(&bin_mcp))?, b"orig-mcp");

    srv.abort();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

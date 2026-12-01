use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use p2a_catalog::{
    discover_archive_url_from_html, parse_aws_icon_zip, parse_curated_rules_yaml,
    parse_generated_catalog_json, validate_archive_entry_path, verify_catalog_content_hash,
    ArchiveSyncOptions, CatalogAssetMode, CatalogOrigin, CatalogRegistry, SyncedCatalogOutput,
    AWS_ICONS_PAGE_URL, EMBEDDED_CURATED_RULES_YAML,
};

pub const MAX_HTML_BYTES: u64 = 5 * 1024 * 1024; // 5 MiB
pub const MAX_ARCHIVE_BYTES: u64 = 150 * 1024 * 1024; // 150 MiB
pub const MAX_REDIRECTS: usize = 5;

const ALLOWED_EXACT_HOSTS: &[&str] = &[
    "aws.amazon.com",
    "github.com",
    "objects.githubusercontent.com",
    "raw.githubusercontent.com",
];

const ALLOWED_SUFFIX_HOSTS: &[&str] = &[".awsstatic.com", ".githubusercontent.com"];

/// Resolves the local runtime icon cache directory (`P2A_CACHE_DIR/icons` or `~/.prompt2aws/icons`).
pub fn default_cache_dir() -> Result<PathBuf, String> {
    if let Some(override_dir) = std::env::var_os("P2A_CACHE_DIR") {
        if !override_dir.is_empty() {
            return Ok(PathBuf::from(override_dir).join("icons"));
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .ok_or_else(|| {
            "unable to determine home directory (set P2A_CACHE_DIR explicitly)".to_string()
        })?;
    Ok(PathBuf::from(home).join(".prompt2aws").join("icons"))
}

/// Validates that `raw_url` uses HTTPS and resolves to an allowlisted public host (SSRF gate).
pub fn validate_allowed_https_url(raw_url: &str) -> Result<String, String> {
    let trimmed = raw_url.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err(format!(
            "SSRF policy rejected URL '{trimmed}': only https:// URLs are permitted"
        ));
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(format!(
            "SSRF policy rejected URL '{trimmed}': invalid authority or embedded credentials"
        ));
    }

    // Reject IPv6 bracketed literals and strip optional :port.
    if authority.starts_with('[') {
        return Err(format!(
            "SSRF policy rejected URL '{trimmed}': IP literals are forbidden"
        ));
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty() {
        return Err(format!("SSRF policy rejected URL '{trimmed}': empty host"));
    }
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.parse::<IpAddr>().is_ok()
    {
        return Err(format!(
            "SSRF policy rejected URL '{trimmed}': loopback/local/IP host '{host}' is forbidden"
        ));
    }

    let allowed = ALLOWED_EXACT_HOSTS.contains(&host.as_str())
        || ALLOWED_SUFFIX_HOSTS
            .iter()
            .any(|suffix| host.ends_with(suffix) && host.len() > suffix.len());
    if !allowed {
        return Err(format!(
            "SSRF policy rejected host '{host}': not in AWS/GitHub allowlist"
        ));
    }

    Ok(trimmed.to_string())
}

/// Downloads bytes over HTTPS with manual redirect allowlist checks, timeouts, and size cap.
pub fn fetch_https_limited(raw_url: &str, max_bytes: u64) -> Result<(Vec<u8>, String), String> {
    let mut current_url = validate_allowed_https_url(raw_url)?;

    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(120)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);

    for _hop in 0..=MAX_REDIRECTS {
        let response = agent
            .get(&current_url)
            .header("User-Agent", "prompt2aws-cli/0.1")
            .call()
            .map_err(|err| format!("HTTPS request failed for '{current_url}': {err}"))?;

        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    format!("redirect ({status}) from '{current_url}' missing Location header")
                })?;
            let next = resolve_redirect_url(&current_url, location)?;
            current_url = validate_allowed_https_url(&next)?;
            continue;
        }

        if !(200..300).contains(&status) {
            return Err(format!(
                "HTTPS request failed for '{current_url}': HTTP status {status}"
            ));
        }

        let mut buf = Vec::new();
        let mut reader = response
            .into_body()
            .into_reader()
            .take(max_bytes.saturating_add(1));
        reader
            .read_to_end(&mut buf)
            .map_err(|err| format!("failed reading response body from '{current_url}': {err}"))?;

        if buf.len() as u64 > max_bytes {
            return Err(format!(
                "response from '{current_url}' exceeded max size limit of {max_bytes} bytes"
            ));
        }
        return Ok((buf, current_url));
    }

    Err(format!(
        "exceeded maximum redirect limit ({MAX_REDIRECTS}) while fetching '{raw_url}'"
    ))
}

fn resolve_redirect_url(base: &str, location: &str) -> Result<String, String> {
    if location.starts_with("https://") || location.starts_with("http://") {
        return Ok(location.to_string());
    }
    if location.starts_with('/') {
        let rest = base
            .strip_prefix("https://")
            .ok_or_else(|| "invalid base URL".to_string())?;
        let authority = rest.split('/').next().unwrap_or("");
        return Ok(format!("https://{authority}{location}"));
    }
    Err(format!(
        "unsupported relative redirect location '{location}' from '{base}'"
    ))
}

/// Summary returned after syncing/updating a catalog directory.
#[derive(Debug)]
pub struct SyncExecutionReport {
    pub unchanged: bool,
    pub target_dir: PathBuf,
    pub output: SyncedCatalogOutput,
    pub uncovered_service_ids: Vec<String>,
}

/// Runs pure ZIP parsing + staged atomic write into `target_dir`.
/// Existing working catalog in `target_dir` is preserved intact on any error.
pub fn sync_from_zip_bytes_to_dir(
    zip_bytes: &[u8],
    archive_url: Option<String>,
    target_dir: &Path,
) -> Result<SyncExecutionReport, String> {
    let options = ArchiveSyncOptions {
        archive_url,
        retrieved_at: Some(utc_epoch_seconds_iso_like()),
        ..ArchiveSyncOptions::default()
    };

    let synced = parse_aws_icon_zip(zip_bytes, &options).map_err(|err| err.to_string())?;
    let rules =
        parse_curated_rules_yaml(EMBEDDED_CURATED_RULES_YAML).map_err(|err| err.to_string())?;
    let coverage = p2a_catalog::compute_rule_coverage(&synced.catalog, &rules);

    // Idempotency check against existing target directory.
    let existing_catalog_path = target_dir.join("catalog.generated.json");
    if existing_catalog_path.is_file() {
        if let Ok(existing_raw) = fs::read_to_string(&existing_catalog_path) {
            if let Ok(existing) = parse_generated_catalog_json(&existing_raw) {
                if existing.content_hash == synced.catalog.content_hash {
                    return Ok(SyncExecutionReport {
                        unchanged: true,
                        target_dir: target_dir.to_path_buf(),
                        output: synced,
                        uncovered_service_ids: coverage.uncovered_service_ids,
                    });
                }
            }
        }
    }

    write_staged_atomic(&synced, target_dir)?;

    Ok(SyncExecutionReport {
        unchanged: false,
        target_dir: target_dir.to_path_buf(),
        output: synced,
        uncovered_service_ids: coverage.uncovered_service_ids,
    })
}

/// Loads ZIP bytes from `--archive`, `--url`, or live AWS icons discovery page, then syncs atomically.
pub fn execute_sync(
    archive_path: Option<&Path>,
    explicit_url: Option<&str>,
    target_dir: &Path,
) -> Result<SyncExecutionReport, String> {
    let (zip_bytes, resolved_url) = if let Some(local_zip) = archive_path {
        let bytes = fs::read(local_zip).map_err(|err| {
            format!(
                "failed to read local archive '{}': {err}",
                local_zip.display()
            )
        })?;
        (bytes, explicit_url.map(ToString::to_string))
    } else if let Some(url) = explicit_url {
        let (bytes, final_url) = fetch_https_limited(url, MAX_ARCHIVE_BYTES)?;
        (bytes, Some(final_url))
    } else {
        let (html_bytes, _) = fetch_https_limited(AWS_ICONS_PAGE_URL, MAX_HTML_BYTES)?;
        let html = String::from_utf8(html_bytes)
            .map_err(|err| format!("AWS icons page HTML was not valid UTF-8: {err}"))?;
        let discovered_url =
            discover_archive_url_from_html(&html).map_err(|err| err.to_string())?;
        let (bytes, final_url) = fetch_https_limited(&discovered_url, MAX_ARCHIVE_BYTES)?;
        (bytes, Some(final_url))
    };

    sync_from_zip_bytes_to_dir(&zip_bytes, resolved_url, target_dir)
}

/// Writes catalog + SVG assets into a sibling staging directory, re-reads and verifies
/// `content_hash` on disk, and performs an atomic swap with rollback on failure.
pub fn write_staged_atomic(synced: &SyncedCatalogOutput, target_dir: &Path) -> Result<(), String> {
    let parent = target_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| {
        format!(
            "failed creating parent directory '{}': {err}",
            parent.display()
        )
    })?;

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let staging_dir = parent.join(format!(".p2a-staging-{pid}-{nonce}"));
    let backup_dir = parent.join(format!(".p2a-backup-{pid}-{nonce}"));

    if let Err(err) = write_and_verify_staging(synced, &staging_dir) {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    let had_existing = target_dir.exists();
    if had_existing {
        if let Err(err) = fs::rename(target_dir, &backup_dir) {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(format!(
                "failed moving existing catalog '{}' to backup: {err}",
                target_dir.display()
            ));
        }
    }

    if let Err(err) = fs::rename(&staging_dir, target_dir) {
        // Rollback previous working catalog.
        if had_existing {
            let _ = fs::rename(&backup_dir, target_dir);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!(
            "failed swapping staged catalog into '{}': {err}",
            target_dir.display()
        ));
    }

    if had_existing {
        let _ = fs::remove_dir_all(&backup_dir);
    }
    Ok(())
}

fn write_and_verify_staging(
    synced: &SyncedCatalogOutput,
    staging_dir: &Path,
) -> Result<(), String> {
    fs::create_dir_all(staging_dir).map_err(|err| {
        format!(
            "failed creating staging directory '{}': {err}",
            staging_dir.display()
        )
    })?;

    for (rel_path, bytes) in &synced.assets {
        validate_archive_entry_path(rel_path).map_err(|err| err.to_string())?;
        let dest = staging_dir.join(rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                format!(
                    "failed creating asset directory '{}': {err}",
                    parent.display()
                )
            })?;
        }
        fs::write(&dest, bytes)
            .map_err(|err| format!("failed writing staged asset '{}': {err}", dest.display()))?;
    }

    let catalog_json = serde_json::to_string_pretty(&synced.catalog)
        .map_err(|err| format!("failed serializing catalog.generated.json: {err}"))?;
    fs::write(
        staging_dir.join("catalog.generated.json"),
        format!("{catalog_json}\n"),
    )
    .map_err(|err| format!("failed writing staged catalog.generated.json: {err}"))?;

    // Re-read & verify staged output before swapping into live cache!
    let _verified = load_registry_from_dir(staging_dir, CatalogOrigin::LocalCache)?;
    Ok(())
}

/// Loads a `CatalogRegistry` following 3-tier priority:
/// 1. Explicit `--catalog <dir>`
/// 2. Local runtime cache (`~/.prompt2aws/icons/`)
/// 3. Embedded baseline snapshot (offline fallback)
pub fn load_catalog_registry(explicit_dir: Option<&Path>) -> Result<CatalogRegistry, String> {
    if let Some(dir) = explicit_dir {
        return load_registry_from_dir(dir, CatalogOrigin::ExplicitDir);
    }

    if let Ok(cache_dir) = default_cache_dir() {
        if cache_dir.join("catalog.generated.json").is_file() {
            match load_registry_from_dir(&cache_dir, CatalogOrigin::LocalCache) {
                Ok(registry) => return Ok(registry),
                Err(err) => {
                    eprintln!(
                        "WARNING: local catalog cache '{}' failed validation ({err}); falling back to embedded baseline",
                        cache_dir.display()
                    );
                }
            }
        }
    }

    CatalogRegistry::load_embedded_baseline().map_err(|err| err.to_string())
}

/// Loads and verifies a catalog directory (`catalog.generated.json`, optional `rules.curated.yaml`,
/// and checks SVG asset availability & `content_hash`).
pub fn load_registry_from_dir(
    dir: &Path,
    origin: CatalogOrigin,
) -> Result<CatalogRegistry, String> {
    let catalog_path = dir.join("catalog.generated.json");
    let raw_catalog = fs::read_to_string(&catalog_path)
        .map_err(|err| format!("failed reading '{}': {err}", catalog_path.display()))?;
    let catalog = parse_generated_catalog_json(&raw_catalog).map_err(|err| err.to_string())?;

    let rules_path = dir.join("rules.curated.yaml");
    let rules = if rules_path.is_file() {
        let raw_rules = fs::read_to_string(&rules_path)
            .map_err(|err| format!("failed reading '{}': {err}", rules_path.display()))?;
        parse_curated_rules_yaml(&raw_rules).map_err(|err| err.to_string())?
    } else {
        parse_curated_rules_yaml(EMBEDDED_CURATED_RULES_YAML).map_err(|err| err.to_string())?
    };

    // Read all declared assets to verify full SVG availability and content_hash.
    let mut loaded_assets = BTreeMap::new();
    let mut all_assets_present = !catalog.icons.is_empty();
    for icon in &catalog.icons {
        validate_archive_entry_path(&icon.asset).map_err(|err| err.to_string())?;
        let asset_path = dir.join(&icon.asset);
        if asset_path.is_file() {
            let bytes = fs::read(&asset_path)
                .map_err(|err| format!("failed reading asset '{}': {err}", asset_path.display()))?;
            loaded_assets.insert(icon.asset.clone(), bytes);
        } else {
            all_assets_present = false;
        }
        if let Some(dark) = &icon.asset_dark {
            validate_archive_entry_path(dark).map_err(|err| err.to_string())?;
            let dark_path = dir.join(dark);
            if dark_path.is_file() {
                let bytes = fs::read(&dark_path).map_err(|err| {
                    format!("failed reading dark asset '{}': {err}", dark_path.display())
                })?;
                loaded_assets.insert(dark.clone(), bytes);
            } else {
                all_assets_present = false;
            }
        }
    }

    let asset_mode = if all_assets_present {
        verify_catalog_content_hash(&catalog, &loaded_assets).map_err(|err| err.to_string())?;
        CatalogAssetMode::FullSvgPack
    } else {
        CatalogAssetMode::MetadataOnly
    };

    CatalogRegistry::from_parts(catalog, rules, asset_mode, origin).map_err(|err| err.to_string())
}

fn utc_epoch_seconds_iso_like() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix:{secs}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_allowlist_blocks_private_http_and_foreign_hosts() {
        assert!(validate_allowed_https_url("https://aws.amazon.com/architecture/icons/").is_ok());
        assert!(
            validate_allowed_https_url("https://d1.awsstatic.com/Icon-package_07312026.zip")
                .is_ok()
        );
        assert!(validate_allowed_https_url("https://github.com/phergoualch/aws-icons").is_ok());
        assert!(validate_allowed_https_url(
            "https://raw.githubusercontent.com/org/repo/main/a.zip"
        )
        .is_ok());

        for bad in [
            "http://aws.amazon.com/architecture/icons/",
            "https://127.0.0.1/test.zip",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/test.zip",
            "https://localhost/test.zip",
            "https://evil.example.com/icon-package.zip",
            "https://aws.amazon.com.evil.com/icon-package.zip",
            "https://user:pass@aws.amazon.com/icon-package.zip",
        ] {
            assert!(
                validate_allowed_https_url(bad).is_err(),
                "expected SSRF rejection for '{bad}'"
            );
        }
    }

    #[test]
    fn staged_sync_preserves_existing_cache_when_new_archive_fails(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_root = std::env::temp_dir().join(format!("p2a-cli-sync-test-{nonce}"));
        let cache_dir = temp_root.join("icons");

        // Build a valid minimal ZIP archive using raw ZIP bytes via p2a-catalog's zip test pattern?
        // Actually we can verify rollback cleanly by writing a valid staged SyncedCatalogOutput first,
        // then attempting to sync corrupt ZIP bytes into the exact same cache_dir!
        let mut assets = BTreeMap::new();
        assets.insert(
            "icons/services/compute/aws-lambda.svg".to_string(),
            b"<svg/>".to_vec(),
        );
        let mut catalog = p2a_schema::catalog::GeneratedCatalog {
            schema_version: 2,
            source: p2a_schema::catalog::CatalogSource {
                page_url: AWS_ICONS_PAGE_URL.to_string(),
                archive_url: None,
                archive_sha256: "sha256:1111".to_string(),
                release_date: Some("2026-07-31".to_string()),
                retrieved_at: None,
            },
            content_hash: String::new(),
            counts: p2a_schema::catalog::CatalogCounts {
                categories: 0,
                services: 1,
                resources: 0,
                groups: 0,
            },
            categories: Vec::new(),
            icons: vec![p2a_schema::catalog::CatalogIconEntry {
                id: "service:compute:aws-lambda".to_string(),
                kind: p2a_schema::CatalogEntryKind::Service,
                name: "AWS Lambda".to_string(),
                full_name: None,
                slug: "aws-lambda".to_string(),
                category: Some("compute".to_string()),
                service_entry_id: None,
                aka: None,
                asset: "icons/services/compute/aws-lambda.svg".to_string(),
                asset_dark: None,
            }],
        };
        catalog.content_hash = p2a_catalog::compute_catalog_content_hash(&catalog, &assets)?;
        let valid_synced = SyncedCatalogOutput { catalog, assets };

        write_staged_atomic(&valid_synced, &cache_dir)?;

        // Verify valid cache loads as FullSvgPack
        let loaded = load_registry_from_dir(&cache_dir, CatalogOrigin::LocalCache)?;
        assert_eq!(loaded.asset_mode(), CatalogAssetMode::FullSvgPack);
        assert!(loaded.get("service:compute:aws-lambda").is_some());

        // Attempting to sync invalid/corrupt ZIP must fail AND leave existing cache untouched!
        let bad_sync = sync_from_zip_bytes_to_dir(b"not-a-zip-archive", None, &cache_dir);
        assert!(bad_sync.is_err());

        let still_valid = load_registry_from_dir(&cache_dir, CatalogOrigin::LocalCache)?;
        assert_eq!(still_valid.asset_mode(), CatalogAssetMode::FullSvgPack);
        assert!(still_valid.get("service:compute:aws-lambda").is_some());

        let _ = fs::remove_dir_all(&temp_root);
        Ok(())
    }
}

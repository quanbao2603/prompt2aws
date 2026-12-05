//! Shared local cache resolution & SSRF-protected official AWS Architecture Icons sync
//! (`aws.amazon.com/architecture/icons/` -> staged atomic write to `~/.prompt2aws/icons`).
//!
//! Security & integrity invariants (`AGENTS.md` §14, `P1-7`):
//! - Every cached catalog directory with local SVG assets is verified against its deterministic
//!   SHA-256 `content_hash` (`compute_catalog_content_hash`) before being trusted.
//! - Tampered, corrupted, or missing SVG assets fail hard instead of loading silently.
//! - Staged writes re-verify `content_hash` before atomic promotion and retain `.previous` backup.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use p2a_catalog::{
    compute_catalog_content_hash, discover_aws_icon_archive_url, parse_aws_icon_zip,
    validate_archive_entry_path, ArchiveParseOptions, ArchiveProvenance, CatalogAssetMode,
    CatalogRegistry, SyncedCatalogOutput, EMBEDDED_CURATED_RULES_YAML, OFFICIAL_AWS_ICONS_PAGE_URL,
};
use p2a_ports::{CancellationCheck, NeverCancelled, PortError};
use serde::{Deserialize, Serialize};

use crate::wiring::InfraError;

pub const GENERATED_CATALOG_FILENAME: &str = "catalog.generated.json";
/// Deterministic map of relative asset path -> verified SVG bytes.
pub type SvgAssetMap = BTreeMap<String, Vec<u8>>;
const MAX_HTML_BYTES: u64 = 5 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 150 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

const ALLOWED_EXACT_HOSTS: &[&str] = &[
    "aws.amazon.com",
    "github.com",
    "objects.githubusercontent.com",
    "raw.githubusercontent.com",
];
const ALLOWED_SUFFIX_HOSTS: &[&str] = &[".awsstatic.com"];

/// Summary returned after syncing official AWS Architecture Icons into the local cache.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IconSyncSummary {
    pub cache_dir: String,
    pub asset_mode: String,
    pub release_date: Option<String>,
    pub content_hash: String,
    pub archive_sha256: String,
    pub total_icons: usize,
    pub svg_assets_written: usize,
    pub unchanged: bool,
}

/// Resolves the shared runtime icon cache directory (`P2A_CACHE_DIR` or `~/.prompt2aws/icons`).
pub fn default_icon_cache_dir() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("P2A_CACHE_DIR") {
        if !custom.is_empty() {
            return Some(PathBuf::from(custom));
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".prompt2aws").join("icons"))
}

/// Loads and cryptographically verifies `CatalogRegistry` + SVG assets from a local directory
/// containing `catalog.generated.json` (and optional `icons/`).
///
/// Rejects tampered or missing SVG assets by recomputing deterministic SHA-256 `content_hash`
/// (`AGENTS.md` §14).
pub fn load_catalog_with_assets_from_dir(
    dir: &Path,
) -> Result<(CatalogRegistry, SvgAssetMap), InfraError> {
    let generated_path = dir.join(GENERATED_CATALOG_FILENAME);
    let json = fs::read_to_string(&generated_path).map_err(|e| {
        InfraError::Catalog(format!(
            "failed reading '{}': {e}",
            generated_path.display()
        ))
    })?;
    let generated = CatalogRegistry::parse_generated_catalog_json(&json)
        .map_err(|e| InfraError::Catalog(e.to_string()))?;
    if !generated.content_hash.starts_with("sha256:") || generated.content_hash.len() <= 7 {
        return Err(InfraError::Catalog(format!(
            "catalog '{}' has invalid or missing SHA-256 content_hash '{}'",
            generated_path.display(),
            generated.content_hash
        )));
    }

    let rules_path = dir.join("rules.curated.yaml");
    let rules_raw = if rules_path.is_file() {
        fs::read_to_string(&rules_path).map_err(|e| {
            InfraError::Catalog(format!("failed reading '{}': {e}", rules_path.display()))
        })?
    } else {
        EMBEDDED_CURATED_RULES_YAML.to_string()
    };
    let rules = CatalogRegistry::parse_curated_rules_yaml(&rules_raw)
        .map_err(|e| InfraError::Catalog(e.to_string()))?;

    let canonical_root = fs::canonicalize(dir).map_err(|e| {
        InfraError::Catalog(format!(
            "failed canonicalizing catalog dir '{}': {e}",
            dir.display()
        ))
    })?;

    let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut missing_assets: Vec<String> = Vec::new();

    for icon in &generated.icons {
        for rel in [Some(icon.asset.as_str()), icon.asset_dark.as_deref()]
            .into_iter()
            .flatten()
        {
            let safe_rel = validate_archive_entry_path(rel).map_err(|e| {
                InfraError::Catalog(format!("unsafe asset path '{rel}' in catalog: {e}"))
            })?;
            let full = safe_join(dir, &safe_rel);
            if full.is_file() {
                let canonical_file = fs::canonicalize(&full).map_err(|e| {
                    InfraError::Catalog(format!(
                        "failed canonicalizing asset '{}': {e}",
                        full.display()
                    ))
                })?;
                if !canonical_file.starts_with(&canonical_root) {
                    return Err(InfraError::Catalog(format!(
                        "asset path '{}' escapes catalog directory '{}'",
                        rel,
                        dir.display()
                    )));
                }
                let bytes = fs::read(&canonical_file).map_err(|e| {
                    InfraError::Catalog(format!("failed reading asset '{}': {e}", full.display()))
                })?;
                assets.insert(safe_rel, bytes);
            } else {
                missing_assets.push(safe_rel);
            }
        }
    }

    let icons_dir_present = dir.join("icons").is_dir();
    let mode = if missing_assets.is_empty() && !generated.icons.is_empty() {
        let computed = compute_catalog_content_hash(&generated, &assets).map_err(|e| {
            InfraError::Catalog(format!("failed computing catalog content_hash: {e}"))
        })?;
        if computed != generated.content_hash {
            return Err(InfraError::Catalog(format!(
                "catalog content_hash mismatch in '{}' (expected {}, computed {})",
                dir.display(),
                generated.content_hash,
                computed
            )));
        }
        CatalogAssetMode::WithAssets
    } else if icons_dir_present || !assets.is_empty() {
        let first_missing = missing_assets
            .first()
            .map(String::as_str)
            .unwrap_or("<unknown>");
        return Err(InfraError::Catalog(format!(
            "corrupted icon cache in '{}': missing {} referenced SVG asset(s) (first: '{first_missing}')",
            dir.display(),
            missing_assets.len()
        )));
    } else {
        CatalogAssetMode::MetadataOnly
    };

    let registry = CatalogRegistry::from_parts(generated, rules, mode)
        .map_err(|e| InfraError::Catalog(e.to_string()))?;
    Ok((registry, assets))
}

/// Loads `CatalogRegistry` from a local directory containing `catalog.generated.json` (and optional `icons/`),
/// enforcing SHA-256 `content_hash` verification over cached catalog & SVG assets (`AGENTS.md` §14).
pub fn load_catalog_from_dir(dir: &Path) -> Result<CatalogRegistry, InfraError> {
    load_catalog_with_assets_from_dir(dir).map(|(reg, _)| reg)
}

/// Writes a parsed `SyncedCatalogOutput` to a sibling staging directory, re-reads and verifies
/// SHA-256 `content_hash` integrity before atomic promotion into `target_dir`.
/// Returns `Ok(true)` when existing cache was already identical (`unchanged`), `Ok(false)` when written.
pub fn write_staged_catalog(
    target_dir: &Path,
    output: &SyncedCatalogOutput,
) -> Result<bool, InfraError> {
    if target_dir.join(GENERATED_CATALOG_FILENAME).is_file() {
        if let Ok(existing) = load_catalog_from_dir(target_dir) {
            if existing.asset_mode() == CatalogAssetMode::WithAssets
                && existing.catalog().content_hash == output.catalog.content_hash
            {
                return Ok(true);
            }
        }
    }

    let parent = target_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| {
        InfraError::Catalog(format!(
            "failed creating parent '{}': {e}",
            parent.display()
        ))
    })?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stage_dir = parent.join(format!(".p2a-icons-stage-{}-{}", std::process::id(), stamp));
    let backup_dir = parent.join(format!(
        ".p2a-icons-backup-{}-{}",
        std::process::id(),
        stamp
    ));

    let stage_res = (|| -> Result<(), InfraError> {
        fs::create_dir_all(&stage_dir)
            .map_err(|e| InfraError::Catalog(format!("failed creating stage dir: {e}")))?;
        let catalog_json = serde_json::to_string_pretty(&output.catalog)
            .map_err(|e| InfraError::Catalog(format!("failed serializing catalog JSON: {e}")))?;
        fs::write(stage_dir.join(GENERATED_CATALOG_FILENAME), catalog_json)
            .map_err(|e| InfraError::Catalog(format!("failed writing catalog JSON: {e}")))?;
        for (rel, bytes) in &output.assets {
            let safe_rel =
                validate_archive_entry_path(rel).map_err(|e| InfraError::Catalog(e.to_string()))?;
            let dst = safe_join(&stage_dir, &safe_rel);
            if let Some(p) = dst.parent() {
                fs::create_dir_all(p)
                    .map_err(|e| InfraError::Catalog(format!("failed creating icon dir: {e}")))?;
            }
            fs::write(&dst, bytes)
                .map_err(|e| InfraError::Catalog(format!("failed writing icon asset: {e}")))?;
        }
        // Re-read & verify staged catalog + SVG checksums BEFORE touching target_dir!
        let verified = load_catalog_from_dir(&stage_dir)?;
        if verified.asset_mode() != CatalogAssetMode::WithAssets {
            return Err(InfraError::Catalog(
                "staged catalog verification failed: missing SVG assets".to_string(),
            ));
        }
        if verified.catalog().content_hash != output.catalog.content_hash {
            return Err(InfraError::Catalog(
                "staged catalog verification failed: content_hash mismatch".to_string(),
            ));
        }
        Ok(())
    })();

    if let Err(err) = stage_res {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    let had_existing = target_dir.exists();
    if had_existing {
        fs::rename(target_dir, &backup_dir).map_err(|e| {
            InfraError::Catalog(format!("failed rotating previous icon cache: {e}"))
        })?;
    }
    if let Err(err) = fs::rename(&stage_dir, target_dir) {
        if had_existing {
            let _ = fs::rename(&backup_dir, target_dir);
        }
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(InfraError::Catalog(format!(
            "failed finalizing icon cache swap: {err}"
        )));
    }
    if had_existing {
        let _ = fs::remove_dir_all(&backup_dir);
    }
    Ok(false)
}

fn validate_sync_url(raw_url: &str) -> Result<String, InfraError> {
    let trimmed = raw_url.trim();
    let Some(without_scheme) = trimmed.strip_prefix("https://") else {
        return Err(InfraError::Port(PortError::policy_denied(format!(
            "SSRF guard rejected non-HTTPS URL: '{trimmed}' (only https:// is permitted)"
        ))));
    };
    if without_scheme.is_empty()
        || without_scheme
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(InfraError::Port(PortError::invalid_input(format!(
            "invalid URL syntax: '{trimmed}'"
        ))));
    }
    let authority_end = without_scheme
        .find(['/', '?', '#'])
        .unwrap_or(without_scheme.len());
    let authority = &without_scheme[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return Err(InfraError::Port(PortError::policy_denied(format!(
            "SSRF guard rejected URL authority: '{trimmed}'"
        ))));
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty()
        || host.parse::<IpAddr>().is_ok()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(InfraError::Port(PortError::policy_denied(format!(
            "SSRF guard rejected host '{host}'"
        ))));
    }
    let allowed = ALLOWED_EXACT_HOSTS.contains(&host.as_str())
        || ALLOWED_SUFFIX_HOSTS
            .iter()
            .any(|suffix| host.ends_with(suffix) && host.len() > suffix.len());
    if !allowed {
        return Err(InfraError::Port(PortError::policy_denied(format!(
            "SSRF guard blocked host '{host}' (not in official AWS allowlist)"
        ))));
    }
    Ok(trimmed.to_string())
}

fn resolve_redirect(current: &str, location: &str) -> Result<String, InfraError> {
    let loc = location.trim();
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return Ok(loc.to_string());
    }
    if loc.starts_with("//") {
        return Ok(format!("https:{loc}"));
    }
    if let Some(rest) = current.strip_prefix("https://") {
        let origin_end = rest.find('/').unwrap_or(rest.len());
        let origin = &rest[..origin_end];
        if loc.starts_with('/') {
            return Ok(format!("https://{origin}{loc}"));
        }
    }
    Err(InfraError::Catalog(format!(
        "unsupported relative redirect '{loc}' from '{current}'"
    )))
}

fn fetch_https_bounded(
    initial_url: &str,
    max_bytes: u64,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, InfraError> {
    if cancel.is_cancelled() {
        return Err(InfraError::Port(PortError::cancelled()));
    }
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(120)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut current_url = validate_sync_url(initial_url)?;

    for hop in 0..=MAX_REDIRECTS {
        if cancel.is_cancelled() {
            return Err(InfraError::Port(PortError::cancelled()));
        }
        let mut response = agent
            .get(&current_url)
            .header("User-Agent", "prompt2aws/0.1")
            .call()
            .map_err(|err| {
                InfraError::Catalog(format!("HTTP request failed for '{current_url}': {err}"))
            })?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(InfraError::Catalog(format!(
                    "redirect limit exceeded ({MAX_REDIRECTS}) while fetching '{initial_url}'"
                )));
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    InfraError::Catalog(format!("redirect HTTP {status} missing Location header"))
                })?;
            let next = resolve_redirect(&current_url, location)?;
            current_url = validate_sync_url(&next)?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(InfraError::Catalog(format!(
                "HTTP {status} while fetching '{current_url}'"
            )));
        }
        let mut reader = response.body_mut().as_reader().take(max_bytes + 1);
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf).map_err(|err| {
            InfraError::Catalog(format!(
                "failed reading response body from '{current_url}': {err}"
            ))
        })?;
        if buf.len() as u64 > max_bytes {
            return Err(InfraError::Catalog(format!(
                "response from '{current_url}' exceeded max size limit ({max_bytes} bytes)"
            )));
        }
        return Ok(buf);
    }
    Err(InfraError::Catalog(format!(
        "redirect loop while fetching '{initial_url}'"
    )))
}

fn safe_join(root: &Path, rel: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for seg in rel.split('/') {
        if !seg.is_empty() {
            out.push(seg);
        }
    }
    out
}

/// Downloads the latest official AWS Architecture Icons ZIP from `aws.amazon.com/architecture/icons/`,
/// cleans SVGs, verifies SHA-256 `content_hash`, atomically stages into `target_dir`, and returns
/// the verified `CatalogRegistry` + `IconSyncSummary`.
pub fn sync_official_aws_icons(
    target_dir: &Path,
) -> Result<(CatalogRegistry, IconSyncSummary), InfraError> {
    let (reg, _, summary) = sync_official_aws_icons_cancellable(target_dir, &NeverCancelled)?;
    Ok((reg, summary))
}

/// Cancellable variant of `sync_official_aws_icons` returning the verified asset map as well.
pub fn sync_official_aws_icons_cancellable(
    target_dir: &Path,
    cancel: &dyn CancellationCheck,
) -> Result<(CatalogRegistry, SvgAssetMap, IconSyncSummary), InfraError> {
    let html_bytes = fetch_https_bounded(OFFICIAL_AWS_ICONS_PAGE_URL, MAX_HTML_BYTES, cancel)?;
    let html = String::from_utf8_lossy(&html_bytes);
    let archive_url = discover_aws_icon_archive_url(&html).ok_or_else(|| {
        InfraError::Catalog(format!(
            "could not discover official Icon-package_*.zip link on '{OFFICIAL_AWS_ICONS_PAGE_URL}'"
        ))
    })?;
    let zip_bytes = fetch_https_bounded(&archive_url, MAX_ARCHIVE_BYTES, cancel)?;
    if cancel.is_cancelled() {
        return Err(InfraError::Port(PortError::cancelled()));
    }
    let provenance = ArchiveProvenance {
        page_url: Some(OFFICIAL_AWS_ICONS_PAGE_URL.to_string()),
        archive_url: Some(archive_url),
        retrieved_at: None,
    };
    let output = parse_aws_icon_zip(&zip_bytes, provenance, ArchiveParseOptions::default())
        .map_err(|e| InfraError::Catalog(format!("failed parsing AWS icon archive: {e}")))?;

    let unchanged = write_staged_catalog(target_dir, &output)?;
    let (registry, assets) = load_catalog_with_assets_from_dir(target_dir)?;
    let summary = IconSyncSummary {
        cache_dir: target_dir.display().to_string(),
        asset_mode: registry.asset_mode().as_str().to_string(),
        release_date: output.catalog.source.release_date.clone(),
        content_hash: output.catalog.content_hash.clone(),
        archive_sha256: output.catalog.source.archive_sha256.clone(),
        total_icons: output.catalog.icons.len(),
        svg_assets_written: output.assets.len(),
        unchanged,
    };
    Ok((registry, assets, summary))
}

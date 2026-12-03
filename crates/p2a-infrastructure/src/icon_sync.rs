//! Shared local cache resolution & SSRF-protected official AWS Architecture Icons sync
//! (`aws.amazon.com/architecture/icons/` -> staged atomic write to `~/.prompt2aws/icons`).

use std::fs;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use p2a_catalog::{
    discover_aws_icon_archive_url, parse_aws_icon_zip, validate_archive_entry_path,
    ArchiveParseOptions, ArchiveProvenance, CatalogAssetMode, CatalogRegistry,
    EMBEDDED_CURATED_RULES_YAML, OFFICIAL_AWS_ICONS_PAGE_URL,
};
use serde::{Deserialize, Serialize};

pub const GENERATED_CATALOG_FILENAME: &str = "catalog.generated.json";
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

/// Loads `CatalogRegistry` from a local directory containing `catalog.generated.json` (and optional `icons/`).
pub fn load_catalog_from_dir(dir: &Path) -> Result<CatalogRegistry, String> {
    let generated_path = dir.join(GENERATED_CATALOG_FILENAME);
    let json = fs::read_to_string(&generated_path)
        .map_err(|e| format!("failed reading '{}': {e}", generated_path.display()))?;
    let generated =
        CatalogRegistry::parse_generated_catalog_json(&json).map_err(|e| e.to_string())?;
    let rules_path = dir.join("rules.curated.yaml");
    let rules_raw = if rules_path.is_file() {
        fs::read_to_string(&rules_path)
            .map_err(|e| format!("failed reading '{}': {e}", rules_path.display()))?
    } else {
        EMBEDDED_CURATED_RULES_YAML.to_string()
    };
    let rules = CatalogRegistry::parse_curated_rules_yaml(&rules_raw).map_err(|e| e.to_string())?;
    let mode = if dir.join("icons").is_dir() {
        CatalogAssetMode::WithAssets
    } else {
        CatalogAssetMode::MetadataOnly
    };
    CatalogRegistry::from_parts(generated, rules, mode).map_err(|e| e.to_string())
}

fn validate_sync_url(raw_url: &str) -> Result<String, String> {
    let trimmed = raw_url.trim();
    let Some(without_scheme) = trimmed.strip_prefix("https://") else {
        return Err(format!(
            "SSRF guard rejected non-HTTPS URL: '{trimmed}' (only https:// is permitted)"
        ));
    };
    if without_scheme.is_empty()
        || without_scheme
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(format!("invalid URL syntax: '{trimmed}'"));
    }
    let authority_end = without_scheme
        .find(['/', '?', '#'])
        .unwrap_or(without_scheme.len());
    let authority = &without_scheme[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return Err(format!("SSRF guard rejected URL authority: '{trimmed}'"));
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
        return Err(format!("SSRF guard rejected host '{host}'"));
    }
    let allowed = ALLOWED_EXACT_HOSTS.contains(&host.as_str())
        || ALLOWED_SUFFIX_HOSTS
            .iter()
            .any(|suffix| host.ends_with(suffix) && host.len() > suffix.len());
    if !allowed {
        return Err(format!(
            "SSRF guard blocked host '{host}' (not in official AWS allowlist)"
        ));
    }
    Ok(trimmed.to_string())
}

fn resolve_redirect(current: &str, location: &str) -> Result<String, String> {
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
    Err(format!(
        "unsupported relative redirect '{loc}' from '{current}'"
    ))
}

fn fetch_https_bounded(initial_url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(120)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut current_url = validate_sync_url(initial_url)?;

    for hop in 0..=MAX_REDIRECTS {
        let mut response = agent
            .get(&current_url)
            .header("User-Agent", "prompt2aws/0.1")
            .call()
            .map_err(|err| format!("HTTP request failed for '{current_url}': {err}"))?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(format!(
                    "redirect limit exceeded ({MAX_REDIRECTS}) while fetching '{initial_url}'"
                ));
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| format!("redirect HTTP {status} missing Location header"))?;
            let next = resolve_redirect(&current_url, location)?;
            current_url = validate_sync_url(&next)?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("HTTP {status} while fetching '{current_url}'"));
        }
        let mut reader = response.body_mut().as_reader().take(max_bytes + 1);
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .map_err(|err| format!("failed reading response body from '{current_url}': {err}"))?;
        if buf.len() as u64 > max_bytes {
            return Err(format!(
                "response from '{current_url}' exceeded max size limit ({max_bytes} bytes)"
            ));
        }
        return Ok(buf);
    }
    Err(format!("redirect loop while fetching '{initial_url}'"))
}

fn safe_join(root: &Path, rel: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for seg in rel.split('/') {
        out.push(seg);
    }
    out
}

/// Downloads the latest official AWS Architecture Icons ZIP from `aws.amazon.com/architecture/icons/`,
/// cleans SVGs, atomically stages into `target_dir`, and returns the reloaded `CatalogRegistry`.
pub fn sync_official_aws_icons(
    target_dir: &Path,
) -> Result<(CatalogRegistry, IconSyncSummary), String> {
    let html_bytes = fetch_https_bounded(OFFICIAL_AWS_ICONS_PAGE_URL, MAX_HTML_BYTES)?;
    let html = String::from_utf8_lossy(&html_bytes);
    let archive_url = discover_aws_icon_archive_url(&html).ok_or_else(|| {
        format!(
            "could not discover official Icon-package_*.zip link on '{OFFICIAL_AWS_ICONS_PAGE_URL}'"
        )
    })?;
    let zip_bytes = fetch_https_bounded(&archive_url, MAX_ARCHIVE_BYTES)?;
    let provenance = ArchiveProvenance {
        page_url: Some(OFFICIAL_AWS_ICONS_PAGE_URL.to_string()),
        archive_url: Some(archive_url),
        retrieved_at: None,
    };
    let output = parse_aws_icon_zip(&zip_bytes, provenance, ArchiveParseOptions::default())
        .map_err(|e| format!("failed parsing AWS icon archive: {e}"))?;

    // Check if existing cache already matches identical content_hash + has icons dir.
    let existing_hash = target_dir
        .join(GENERATED_CATALOG_FILENAME)
        .is_file()
        .then(|| fs::read_to_string(target_dir.join(GENERATED_CATALOG_FILENAME)).ok())
        .flatten()
        .and_then(|raw| CatalogRegistry::parse_generated_catalog_json(&raw).ok())
        .map(|c| c.content_hash);

    let unchanged = existing_hash.as_deref() == Some(output.catalog.content_hash.as_str())
        && target_dir.join("icons").is_dir();

    if !unchanged {
        let parent = target_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed creating parent '{}': {e}", parent.display()))?;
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

        let stage_res = (|| -> Result<(), String> {
            fs::create_dir_all(&stage_dir)
                .map_err(|e| format!("failed creating stage dir: {e}"))?;
            let catalog_json = serde_json::to_string_pretty(&output.catalog)
                .map_err(|e| format!("failed serializing catalog JSON: {e}"))?;
            fs::write(stage_dir.join(GENERATED_CATALOG_FILENAME), catalog_json)
                .map_err(|e| format!("failed writing catalog JSON: {e}"))?;
            for (rel, bytes) in &output.assets {
                let safe_rel = validate_archive_entry_path(rel).map_err(|e| e.to_string())?;
                let dst = safe_join(&stage_dir, &safe_rel);
                if let Some(p) = dst.parent() {
                    fs::create_dir_all(p).map_err(|e| format!("failed creating icon dir: {e}"))?;
                }
                fs::write(&dst, bytes).map_err(|e| format!("failed writing icon asset: {e}"))?;
            }
            Ok(())
        })();

        if let Err(err) = stage_res {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(err);
        }

        let had_existing = target_dir.exists();
        if had_existing {
            fs::rename(target_dir, &backup_dir)
                .map_err(|e| format!("failed rotating previous icon cache: {e}"))?;
        }
        if let Err(err) = fs::rename(&stage_dir, target_dir) {
            if had_existing {
                let _ = fs::rename(&backup_dir, target_dir);
            }
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(format!("failed finalizing icon cache swap: {err}"));
        }
        if had_existing {
            let _ = fs::remove_dir_all(&backup_dir);
        }
    }

    let registry = load_catalog_from_dir(target_dir)?;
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
    Ok((registry, summary))
}

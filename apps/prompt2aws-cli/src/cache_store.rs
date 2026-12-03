use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_catalog::{
    compute_catalog_content_hash, validate_archive_entry_path, CatalogAssetMode, CatalogRegistry,
    SyncedCatalogOutput, EMBEDDED_CURATED_RULES_YAML,
};

pub const GENERATED_CATALOG_FILENAME: &str = "catalog.generated.json";
pub const CURATED_RULES_FILENAME: &str = "rules.curated.yaml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogOrigin {
    ExplicitDir(PathBuf),
    LocalCache(PathBuf),
    EmbeddedSnapshot,
}

impl CatalogOrigin {
    pub fn describe(&self) -> String {
        match self {
            Self::ExplicitDir(p) => format!("explicit directory ({})", p.display()),
            Self::LocalCache(p) => format!("local cache ({})", p.display()),
            Self::EmbeddedSnapshot => "embedded metadata snapshot".to_string(),
        }
    }

    pub fn root_dir(&self) -> Option<&Path> {
        match self {
            Self::ExplicitDir(p) | Self::LocalCache(p) => Some(p.as_path()),
            Self::EmbeddedSnapshot => None,
        }
    }
}

/// Path-safe filesystem implementation of `IconAssetProvider` confined to a catalog directory.
#[derive(Debug, Clone)]
pub struct FilesystemIconAssetProvider {
    root: Option<PathBuf>,
}

impl FilesystemIconAssetProvider {
    pub fn from_origin(origin: &CatalogOrigin) -> Self {
        Self {
            root: origin.root_dir().map(Path::to_path_buf),
        }
    }
}

impl p2a_export::IconAssetProvider for FilesystemIconAssetProvider {
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>> {
        let root = self.root.as_ref()?;
        // Strictly reject path traversal, drive letters, UNC paths, and control chars.
        let safe_rel = validate_archive_entry_path(relative_asset_path).ok()?;
        let mut full = root.clone();
        for segment in safe_rel.split('/') {
            full.push(segment);
        }
        let canonical_root = fs::canonicalize(root).ok()?;
        let canonical_file = fs::canonicalize(&full).ok()?;
        if !canonical_file.starts_with(&canonical_root) {
            return None;
        }
        fs::read(canonical_file).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    Written,
    Unchanged,
}

/// Resolves the runtime icon cache directory (`P2A_CACHE_DIR` override or `~/.prompt2aws/icons`).
pub fn default_cache_dir() -> Result<PathBuf, String> {
    if let Some(custom) = std::env::var_os("P2A_CACHE_DIR") {
        if !custom.is_empty() {
            return Ok(PathBuf::from(custom));
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .ok_or_else(|| "cannot resolve home directory (USERPROFILE/HOME unset)".to_string())?;
    Ok(PathBuf::from(home).join(".prompt2aws").join("icons"))
}

/// Loads `CatalogRegistry` with strict priority:
/// 1. Explicit `--catalog <dir>` (must exist and validate cleanly)
/// 2. Local cache `~/.prompt2aws/icons/` (if present and valid)
/// 3. Embedded baseline snapshot (`MetadataOnly`, offline-safe)
pub fn load_catalog_registry(
    explicit_dir: Option<&Path>,
) -> Result<(CatalogRegistry, CatalogOrigin), String> {
    if let Some(dir) = explicit_dir {
        let reg = load_registry_from_dir(dir)?;
        return Ok((reg, CatalogOrigin::ExplicitDir(dir.to_path_buf())));
    }

    if let Ok(cache_dir) = default_cache_dir() {
        if cache_dir.join(GENERATED_CATALOG_FILENAME).is_file() {
            match load_registry_from_dir(&cache_dir) {
                Ok(reg) => return Ok((reg, CatalogOrigin::LocalCache(cache_dir))),
                Err(err) => {
                    eprintln!(
                        "WARNING: ignoring invalid local catalog cache at '{}': {err}",
                        cache_dir.display()
                    );
                }
            }
        }
    }

    let reg = CatalogRegistry::from_embedded()
        .map_err(|err| format!("failed to load embedded catalog snapshot: {err}"))?;
    Ok((reg, CatalogOrigin::EmbeddedSnapshot))
}

/// Loads and validates a catalog directory on disk, verifying schema, asset presence,
/// and deterministic `content_hash` before trusting it.
pub fn load_registry_from_dir(dir: &Path) -> Result<CatalogRegistry, String> {
    let catalog_path = dir.join(GENERATED_CATALOG_FILENAME);
    let catalog_raw = fs::read_to_string(&catalog_path)
        .map_err(|err| format!("failed reading '{}': {err}", catalog_path.display()))?;
    let catalog = CatalogRegistry::parse_generated_catalog_json(&catalog_raw).map_err(|err| {
        format!(
            "invalid generated catalog '{}': {err}",
            catalog_path.display()
        )
    })?;

    let rules_path = dir.join(CURATED_RULES_FILENAME);
    let rules_raw = if rules_path.is_file() {
        fs::read_to_string(&rules_path)
            .map_err(|err| format!("failed reading '{}': {err}", rules_path.display()))?
    } else {
        EMBEDDED_CURATED_RULES_YAML.to_string()
    };
    let rules = CatalogRegistry::parse_curated_rules_yaml(&rules_raw)
        .map_err(|err| format!("invalid curated rules: {err}"))?;

    // Check whether all referenced SVG assets exist on disk; if so, verify full content_hash.
    let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut all_assets_present = !catalog.icons.is_empty();

    for icon in &catalog.icons {
        for rel in [Some(icon.asset.as_str()), icon.asset_dark.as_deref()]
            .into_iter()
            .flatten()
        {
            let safe_rel = validate_archive_entry_path(rel)
                .map_err(|err| format!("unsafe asset path '{rel}' in catalog: {err}"))?;
            let full = safe_join(dir, &safe_rel);
            if full.is_file() {
                let bytes = fs::read(&full)
                    .map_err(|err| format!("failed reading asset '{}': {err}", full.display()))?;
                assets.insert(safe_rel, bytes);
            } else {
                all_assets_present = false;
            }
        }
    }

    let asset_mode = if all_assets_present {
        let computed = compute_catalog_content_hash(&catalog, &assets)
            .map_err(|err| format!("failed computing content hash: {err}"))?;
        if computed != catalog.content_hash {
            return Err(format!(
                "catalog content_hash mismatch in '{}' (expected {}, computed {})",
                dir.display(),
                catalog.content_hash,
                computed
            ));
        }
        CatalogAssetMode::WithAssets
    } else {
        CatalogAssetMode::MetadataOnly
    };

    CatalogRegistry::from_parts(catalog, rules, asset_mode)
        .map_err(|err| format!("failed building catalog registry: {err}"))
}

/// Writes `SyncedCatalogOutput` to a sibling staging directory, re-reads and verifies
/// schema + asset files + `content_hash`, and only then atomically swaps into `target_dir`.
/// On any failure, staging is cleaned up and any existing `target_dir` remains untouched.
pub fn write_staged_catalog(
    target_dir: &Path,
    output: &SyncedCatalogOutput,
) -> Result<WriteOutcome, String> {
    // Idempotency check: skip writing if existing target already matches content_hash with full assets.
    if target_dir.join(GENERATED_CATALOG_FILENAME).is_file() {
        if let Ok(existing) = load_registry_from_dir(target_dir) {
            if existing.asset_mode() == CatalogAssetMode::WithAssets
                && existing.catalog().content_hash == output.catalog.content_hash
            {
                return Ok(WriteOutcome::Unchanged);
            }
        }
    }

    let parent = target_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|err| format!("failed creating parent dir '{}': {err}", parent.display()))?;

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let staging_dir = parent.join(format!(".p2a-staging-{pid}-{nonce}"));
    let backup_dir = parent.join(format!(".p2a-backup-{pid}-{nonce}"));

    // Write everything inside staging_dir first.
    let write_res = (|| -> Result<(), String> {
        fs::create_dir_all(&staging_dir)
            .map_err(|err| format!("failed creating staging dir: {err}"))?;

        for (rel_path, svg_bytes) in &output.assets {
            let safe_rel = validate_archive_entry_path(rel_path)
                .map_err(|err| format!("unsafe asset path '{rel_path}': {err}"))?;
            let dest = safe_join(&staging_dir, &safe_rel);
            if let Some(p) = dest.parent() {
                fs::create_dir_all(p)
                    .map_err(|err| format!("failed creating asset dir '{}': {err}", p.display()))?;
            }
            fs::write(&dest, svg_bytes)
                .map_err(|err| format!("failed writing asset '{}': {err}", dest.display()))?;
        }

        let catalog_json = serde_json::to_string_pretty(&output.catalog)
            .map_err(|err| format!("failed serializing catalog.generated.json: {err}"))?;
        fs::write(
            staging_dir.join(GENERATED_CATALOG_FILENAME),
            format!("{catalog_json}\n"),
        )
        .map_err(|err| format!("failed writing staged catalog.generated.json: {err}"))?;

        // Re-read & verify staged output before touching target_dir!
        let verified = load_registry_from_dir(&staging_dir)?;
        if verified.asset_mode() != CatalogAssetMode::WithAssets {
            return Err("staged catalog verification failed: missing SVG assets".to_string());
        }
        if verified.catalog().content_hash != output.catalog.content_hash {
            return Err("staged catalog verification failed: content hash mismatch".to_string());
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    // Atomic-style swap with rollback on Windows & Unix.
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
        // Rollback backup if swap failed.
        if had_existing {
            let _ = fs::rename(&backup_dir, target_dir);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!(
            "failed promoting staged catalog to '{}': {err}",
            target_dir.display()
        ));
    }

    // Keep previous active snapshot as `<target>.previous` for deterministic rollback (Refactor R3).
    let previous_dir = previous_snapshot_dir(target_dir);
    if had_existing {
        let _ = fs::remove_dir_all(&previous_dir);
        if fs::rename(&backup_dir, &previous_dir).is_err() {
            let _ = fs::remove_dir_all(&backup_dir);
        }
    }

    Ok(WriteOutcome::Written)
}

/// Returns the sibling directory retaining the previous active catalog snapshot for rollback.
pub fn previous_snapshot_dir(target_dir: &Path) -> PathBuf {
    let name = target_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("icons");
    target_dir.with_file_name(format!("{name}.previous"))
}

/// Atomically rolls back `target_dir` to its retained `.previous` catalog snapshot if valid.
#[allow(dead_code)]
pub fn rollback_staged_catalog(target_dir: &Path) -> Result<String, String> {
    let prev = previous_snapshot_dir(target_dir);
    if !prev.join(GENERATED_CATALOG_FILENAME).is_file() {
        return Err(format!(
            "no previous catalog snapshot available at '{}'",
            prev.display()
        ));
    }
    let verified = load_registry_from_dir(&prev)?;
    let hash = verified.catalog().content_hash.clone();
    let failed_current =
        target_dir.with_file_name(format!(".p2a-rolled-back-{}", std::process::id()));
    if target_dir.exists() {
        let _ = fs::remove_dir_all(&failed_current);
        fs::rename(target_dir, &failed_current)
            .map_err(|err| format!("failed moving current catalog aside: {err}"))?;
    }
    if let Err(err) = fs::rename(&prev, target_dir) {
        if failed_current.exists() {
            let _ = fs::rename(&failed_current, target_dir);
        }
        return Err(format!("failed restoring previous catalog snapshot: {err}"));
    }
    let _ = fs::remove_dir_all(&failed_current);
    Ok(hash)
}

fn safe_join(base: &Path, normalized_rel: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for segment in normalized_rel.split('/') {
        if !segment.is_empty() {
            out.push(segment);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use p2a_catalog::{
        compute_catalog_content_hash, CatalogAssetMode, SyncedCatalogOutput,
        GENERATED_CATALOG_SCHEMA_VERSION,
    };
    use p2a_schema::catalog::{
        CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
    };
    use p2a_schema::CatalogEntryKind;

    use super::{
        load_registry_from_dir, rollback_staged_catalog, write_staged_catalog, WriteOutcome,
    };

    fn temp_test_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "p2a-cli-test-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn make_valid_output(
        svg_body: &[u8],
    ) -> Result<SyncedCatalogOutput, Box<dyn std::error::Error>> {
        let mut assets = BTreeMap::new();
        assets.insert(
            "icons/services/compute/aws-lambda.svg".to_string(),
            svg_body.to_vec(),
        );
        let mut catalog = GeneratedCatalog {
            schema_version: GENERATED_CATALOG_SCHEMA_VERSION,
            source: CatalogSource {
                page_url: "https://aws.amazon.com/architecture/icons/".to_string(),
                archive_url: None,
                archive_sha256: "sha256:test".to_string(),
                release_date: Some("2026-07-31".to_string()),
                retrieved_at: None,
            },
            content_hash: String::new(),
            counts: CatalogCounts {
                categories: 1,
                services: 1,
                resources: 0,
                groups: 0,
            },
            categories: vec![CatalogCategory {
                slug: "compute".to_string(),
                name: "Compute".to_string(),
            }],
            icons: vec![CatalogIconEntry {
                id: "service:compute:aws-lambda".to_string(),
                kind: CatalogEntryKind::Service,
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
        catalog.content_hash = compute_catalog_content_hash(&catalog, &assets)?;
        Ok(SyncedCatalogOutput { catalog, assets })
    }

    #[test]
    fn staged_write_is_idempotent_and_preserves_existing_cache_on_validation_failure(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let root = temp_test_dir("atomic-swap");
        let target = root.join("icons");

        let good_v1 = make_valid_output(b"<svg>v1</svg>")?;
        assert_eq!(
            write_staged_catalog(&target, &good_v1)?,
            WriteOutcome::Written
        );

        // Second write with identical content_hash is a clean no-op
        assert_eq!(
            write_staged_catalog(&target, &good_v1)?,
            WriteOutcome::Unchanged
        );

        // Corrupted output (mismatched content_hash) must FAIL and leave v1 completely intact!
        let mut bad_v2 = make_valid_output(b"<svg>v2-bad</svg>")?;
        bad_v2.catalog.content_hash = "sha256:corrupted".to_string();
        assert!(write_staged_catalog(&target, &bad_v2).is_err());

        let reloaded = load_registry_from_dir(&target)?;
        assert_eq!(reloaded.asset_mode(), CatalogAssetMode::WithAssets);
        assert_eq!(
            reloaded.catalog().content_hash,
            good_v1.catalog.content_hash
        );

        // Promote valid v2, then verify deterministic rollback restores v1.
        let good_v2 = make_valid_output(b"<svg>v2-good</svg>")?;
        assert_eq!(
            write_staged_catalog(&target, &good_v2)?,
            WriteOutcome::Written
        );
        let rolled_back_hash = rollback_staged_catalog(&target)?;
        assert_eq!(rolled_back_hash, good_v1.catalog.content_hash);

        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}

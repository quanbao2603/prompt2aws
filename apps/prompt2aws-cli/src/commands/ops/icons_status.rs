//! `icons status [--verify-hash] [--json]` subcommand (`C3-3`).
//!
//! Computes deterministic SHA-256 `compute_catalog_content_hash` over the active cached or
//! embedded catalog metadata and verified SVG assets, failing with exit code `1` when
//! `--verify-hash` detects tampering, corruption, or missing SVG assets.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use clap::Args;
use p2a_application::redact_chat_text;
use p2a_catalog::{
    compute_catalog_content_hash, validate_archive_entry_path, CatalogAssetMode, CatalogRegistry,
    EMBEDDED_CATALOG_JSON,
};
use p2a_schema::catalog::GeneratedCatalog;

use crate::commands::input::{
    current_dir_canonical, is_reparse_or_symlink, read_bounded_file_bytes,
    resolve_and_check_no_reparse,
};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{
    build_icon_status_runtime, resolve_default_icon_cache_dir, CliReadAccess as _,
};
use crate::composition_opts::{current_working_dir, resolve_runtime_paths, CliRuntimeOptions};

const GENERATED_CATALOG_FILENAME: &str = "catalog.generated.json";
const MAX_CATALOG_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_SINGLE_ICON_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Args)]
pub struct IconsStatusArgs {
    /// Recompute SHA-256 content_hash via `compute_catalog_content_hash` and exit 1 on mismatch.
    #[arg(long)]
    pub verify_hash: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug)]
struct CatalogStatusReport {
    source_kind: &'static str,
    origin: String,
    asset_mode: &'static str,
    schema_version: Option<u32>,
    release_date: Option<String>,
    declared_content_hash: Option<String>,
    computed_content_hash: Option<String>,
    svg_assets_checked: usize,
    missing_assets_count: usize,
    verified: bool,
    error_code: Option<&'static str>,
    error: Option<String>,
}

impl CatalogStatusReport {
    fn new(source_kind: &'static str, origin: impl Into<String>) -> Self {
        Self {
            source_kind,
            origin: origin.into(),
            asset_mode: "unknown",
            schema_version: None,
            release_date: None,
            declared_content_hash: None,
            computed_content_hash: None,
            svg_assets_checked: 0,
            missing_assets_count: 0,
            verified: false,
            error_code: None,
            error: None,
        }
    }

    fn with_catalog_meta(mut self, cat: &GeneratedCatalog) -> Self {
        self.schema_version = Some(cat.schema_version);
        self.release_date = cat.source.release_date.clone();
        self.declared_content_hash = Some(cat.content_hash.clone());
        self
    }

    fn fail(mut self, code: &'static str, msg: impl Into<String>) -> Self {
        self.verified = false;
        self.error_code = Some(code);
        self.error = Some(redact_chat_text(&msg.into()));
        self
    }

    fn collect_assets(
        &mut self,
        canon_root: &Path,
        generated: &GeneratedCatalog,
    ) -> Result<BTreeMap<String, Vec<u8>>, (&'static str, String)> {
        let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut missing_assets: Vec<String> = Vec::new();
        for icon in &generated.icons {
            for rel in [Some(icon.asset.as_str()), icon.asset_dark.as_deref()]
                .into_iter()
                .flatten()
            {
                let safe_rel = validate_archive_entry_path(rel).map_err(|err| {
                    (
                        "CATALOG_ASSET_PATH_INVALID",
                        format!("disallowed asset path '{rel}': {err}"),
                    )
                })?;
                let rel_path: PathBuf = safe_rel.split('/').filter(|s| !s.is_empty()).collect();
                let full = resolve_and_check_no_reparse(&rel_path, canon_root)
                    .map_err(|err| ("CATALOG_ASSET_SYMLINK_REJECTED", err.message))?;
                if !full.starts_with(canon_root) {
                    return Err((
                        "CATALOG_ASSET_ESCAPE",
                        format!("asset '{safe_rel}' escapes catalog directory"),
                    ));
                }
                if let Ok(meta) = fs::symlink_metadata(&full) {
                    if is_reparse_or_symlink(&meta) {
                        return Err((
                            "CATALOG_ASSET_SYMLINK_REJECTED",
                            format!("refusing symlink/reparse asset '{safe_rel}'"),
                        ));
                    }
                    if meta.is_file() {
                        let canon_asset = fs::canonicalize(&full)
                            .ok()
                            .filter(|c| c.starts_with(canon_root))
                            .ok_or_else(|| {
                                (
                                    "CATALOG_ASSET_ESCAPE",
                                    format!("asset '{safe_rel}' escapes catalog directory"),
                                )
                            })?;
                        let bytes =
                            read_bounded_file_bytes(&canon_asset, MAX_SINGLE_ICON_BYTES, &safe_rel)
                                .map_err(|err| ("CATALOG_ASSET_UNREADABLE", err.message))?;
                        assets.insert(safe_rel, bytes);
                        continue;
                    }
                }
                missing_assets.push(safe_rel);
            }
        }
        self.svg_assets_checked = assets.len();
        self.missing_assets_count = missing_assets.len();
        let icons_dir_present = fs::symlink_metadata(canon_root.join("icons"))
            .map(|m| m.is_dir() && !is_reparse_or_symlink(&m))
            .unwrap_or(false);
        if missing_assets.is_empty() && !generated.icons.is_empty() {
            self.asset_mode = CatalogAssetMode::WithAssets.as_str();
            Ok(assets)
        } else if icons_dir_present || !assets.is_empty() {
            let first = missing_assets
                .first()
                .map(String::as_str)
                .unwrap_or("<unknown>");
            self.asset_mode = "corrupted";
            Err((
                "CATALOG_ASSETS_MISSING",
                format!(
                    "corrupted catalog cache: missing {} SVG asset(s) (first: '{first}')",
                    missing_assets.len()
                ),
            ))
        } else {
            self.asset_mode = CatalogAssetMode::MetadataOnly.as_str();
            Ok(assets)
        }
    }

    fn verify_dir(dir: &Path, is_explicit: bool) -> Self {
        let source_kind = if is_explicit {
            "explicit_dir"
        } else {
            "local_cache"
        };
        let mut report = Self::new(source_kind, dir.display().to_string());
        let canon_root = match canonicalize_catalog_dir(dir) {
            Ok(c) => c,
            Err((code, msg)) => return report.fail(code, msg),
        };
        let gen_path = canon_root.join("catalog.generated.json");
        let raw_bytes = match read_bounded_file_bytes(
            &gen_path,
            MAX_CATALOG_JSON_BYTES,
            "catalog.generated.json",
        ) {
            Ok(b) => b,
            Err(err) => return report.fail("CATALOG_JSON_UNREADABLE", err.message),
        };
        let raw_str = match std::str::from_utf8(&raw_bytes) {
            Ok(s) => s,
            Err(_) => {
                return report.fail(
                    "CATALOG_JSON_INVALID",
                    "catalog.generated.json must be valid UTF-8",
                );
            }
        };
        let generated = match CatalogRegistry::parse_generated_catalog_json(raw_str) {
            Ok(g) => g,
            Err(err) => return report.fail("CATALOG_JSON_INVALID", err.to_string()),
        };
        report = report.with_catalog_meta(&generated);
        let declared = generated.content_hash.clone();
        if !declared.starts_with("sha256:") || declared.len() <= 7 {
            return report.fail(
                "CATALOG_HASH_INVALID",
                format!("catalog.generated.json has invalid content_hash '{declared}'"),
            );
        }

        let assets = match report.collect_assets(&canon_root, &generated) {
            Ok(map) => map,
            Err((code, msg)) => return report.fail(code, msg),
        };
        let computed = match compute_catalog_content_hash(&generated, &assets) {
            Ok(h) => h,
            Err(err) => return report.fail("CATALOG_HASH_COMPUTE_FAILED", err.to_string()),
        };
        report.computed_content_hash = Some(computed.clone());
        if computed != declared {
            return report.fail(
                "CATALOG_HASH_MISMATCH",
                format!("catalog content_hash mismatch (declared {declared}, computed {computed})"),
            );
        }
        report.verified = true;
        report
    }

    fn verify_embedded(loaded_hash: &str) -> Self {
        let mut report = Self::new("embedded", "embedded metadata snapshot");
        report.asset_mode = CatalogAssetMode::MetadataOnly.as_str();
        let cat = match CatalogRegistry::parse_generated_catalog_json(EMBEDDED_CATALOG_JSON) {
            Ok(c) => c,
            Err(err) => return report.fail("CATALOG_JSON_INVALID", err.to_string()),
        };
        report = report.with_catalog_meta(&cat);
        let empty_assets = BTreeMap::new();
        let computed = match compute_catalog_content_hash(&cat, &empty_assets) {
            Ok(h) => h,
            Err(err) => return report.fail("CATALOG_HASH_COMPUTE_FAILED", err.to_string()),
        };
        report.computed_content_hash = Some(computed.clone());
        if computed != cat.content_hash || computed != loaded_hash {
            return report.fail(
                "CATALOG_HASH_MISMATCH",
                format!(
                    "embedded catalog hash mismatch (declared {}, loaded {loaded_hash}, computed {computed})",
                    cat.content_hash
                ),
            );
        }
        report.verified = true;
        report
    }

    fn emit(&self, json: bool) -> Result<(), CliFailure> {
        if json {
            let pretty = serde_json::to_string_pretty(&self.to_json())
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{pretty}");
        } else {
            println!(
                "Catalog Status : {} ({})",
                if self.verified { "OK" } else { "FAILED" },
                self.source_kind
            );
            println!("  origin       : {}", self.origin);
            println!("  asset_mode   : {}", self.asset_mode);
            println!(
                "  declared_hash: {}",
                self.declared_content_hash.as_deref().unwrap_or("-")
            );
            println!(
                "  computed_hash: {}",
                self.computed_content_hash.as_deref().unwrap_or("-")
            );
            println!("  svg_checked  : {}", self.svg_assets_checked);
            if let Some(err) = &self.error {
                println!("  error        : {err}");
            }
        }
        Ok(())
    }

    fn enforce_hash_verification(self) -> Result<(), CliFailure> {
        if self.verified {
            return Ok(());
        }
        let code = self.error_code.unwrap_or("CATALOG_HASH_MISMATCH");
        let msg = self
            .error
            .unwrap_or_else(|| "catalog content_hash verification failed".to_string());
        Err(CliFailure::validation(msg).with_error_code(code))
    }

    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema_version": 1,
            "source_kind": self.source_kind,
            "origin": self.origin,
            "asset_mode": self.asset_mode,
            "catalog_schema_version": self.schema_version,
            "release_date": self.release_date,
            "declared_content_hash": self.declared_content_hash,
            "computed_content_hash": self.computed_content_hash,
            "svg_assets_checked": self.svg_assets_checked,
            "missing_assets_count": self.missing_assets_count,
            "verified": self.verified,
            "hash_matches": self.verified,
            "error_code": self.error_code,
            "error": self.error,
        })
    }
}

fn canonicalize_catalog_dir(dir: &Path) -> Result<PathBuf, (&'static str, String)> {
    let cwd = current_dir_canonical().map_err(|e| ("CATALOG_DIR_UNREADABLE", e.message))?;
    let resolved = resolve_and_check_no_reparse(dir, &cwd)
        .map_err(|e| ("CATALOG_SYMLINK_REJECTED", e.message))?;
    match fs::symlink_metadata(&resolved) {
        Ok(m) if !is_reparse_or_symlink(&m) && m.is_dir() => {}
        Ok(_) => {
            return Err((
                "CATALOG_NOT_A_DIRECTORY",
                format!(
                    "catalog path '{}' is not a regular non-symlink directory",
                    dir.display()
                ),
            ));
        }
        Err(err) => {
            return Err((
                "CATALOG_DIR_MISSING",
                format!("cannot access catalog directory '{}': {err}", dir.display()),
            ));
        }
    }
    fs::canonicalize(&resolved).map_err(|err| {
        (
            "CATALOG_DIR_UNREADABLE",
            format!("failed canonicalizing '{}': {err}", dir.display()),
        )
    })
}

fn resolve_catalog_dir_for_status(
    global: &GlobalCliArgs,
) -> Result<Option<(PathBuf, bool)>, CliFailure> {
    let cwd = current_working_dir()?;
    let paths = resolve_runtime_paths(&cwd, &CliRuntimeOptions::compute_only(global));
    if let Some(explicit) = paths.catalog_dir {
        return Ok(Some((explicit, true)));
    }
    if let Ok(cache_dir) = resolve_default_icon_cache_dir() {
        let gen_file = cache_dir.join(GENERATED_CATALOG_FILENAME);
        if fs::symlink_metadata(&gen_file).is_ok() {
            return Ok(Some((cache_dir, false)));
        }
    }
    Ok(None)
}

pub fn run_icons_status(args: IconsStatusArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = build_icon_status_runtime(global)?;
    let loaded_hash = runtime.read_services().catalog_summary().content_hash;
    let report = match resolve_catalog_dir_for_status(global)? {
        Some((dir, is_explicit)) => CatalogStatusReport::verify_dir(&dir, is_explicit),
        None => CatalogStatusReport::verify_embedded(&loaded_hash),
    };

    report.emit(args.json)?;

    if args.verify_hash {
        report.enforce_hash_verification()?;
    }
    Ok(())
}

//! Contract tests for `CORE-P0-5`: in-memory `SvgAssetMap` caching in `FsIconAssetResolver`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use p2a_adapters::catalog_sync::{
    write_staged_catalog, FsIconAssetResolver, OfficialCatalogSyncAdapter,
};
use p2a_catalog::{
    compute_catalog_content_hash, SyncedCatalogOutput, GENERATED_CATALOG_SCHEMA_VERSION,
};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::{CatalogCacheReader, IconAssetResolverPort, PortErrorCategory};
use p2a_schema::catalog::{
    CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
};
use p2a_schema::CatalogEntryKind;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!(
        "p2a_core_p0_icons_{label}_{}_{nanos}",
        std::process::id()
    ))
}

fn sample_synced_catalog(svg: &[u8]) -> Result<SyncedCatalogOutput, Box<dyn std::error::Error>> {
    let rel = "icons/services/compute/aws-lambda.svg".to_string();
    let mut assets = BTreeMap::new();
    assets.insert(rel.clone(), svg.to_vec());
    let mut catalog = GeneratedCatalog {
        schema_version: GENERATED_CATALOG_SCHEMA_VERSION,
        source: CatalogSource {
            page_url: "https://aws.amazon.com/architecture/icons/".to_string(),
            archive_url: None,
            archive_sha256: "sha256:test-archive".to_string(),
            release_date: Some("2026-12-01".to_string()),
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
            aka: Some("Lambda".to_string()),
            asset: rel,
            asset_dark: None,
        }],
    };
    catalog.content_hash = compute_catalog_content_hash(&catalog, &assets)?;
    Ok(SyncedCatalogOutput { catalog, assets })
}

#[test]
fn app_container_caches_verified_svg_assets_in_memory_without_disk_reread() -> TestResult {
    let dir = temp_dir("startup_cache");
    let catalog_dir = dir.join("icons_cache");
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64"/></svg>"#;
    let out = sample_synced_catalog(svg)?;
    write_staged_catalog(&catalog_dir, &out)?;

    let cfg = AppContainerConfig {
        config: P2aConfig {
            workspace_dir: dir.join("ws"),
            db_path: dir.join("ws.sqlite"),
            catalog_dir: Some(catalog_dir.clone()),
            ..P2aConfig::default()
        },
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: true,
        use_embedded_catalog_only: false,
        disable_os_keyring: true,
    };
    let container = AppContainer::build(cfg)?;

    // Remove the entire catalog directory from disk after startup!
    // FsIconAssetResolver MUST still serve verified SVG bytes from in-memory RwLock cache (0 syscalls).
    fs::remove_dir_all(&catalog_dir)?;
    let loaded = container
        .services()
        .catalog
        .resolve_icon_svg("icons/services/compute/aws-lambda.svg")?
        .ok_or("expected in-memory cached SVG hit after deleting disk cache")?;
    assert_eq!(loaded, svg);
    assert!(container
        .services()
        .catalog
        .resolve_icon_svg("icons/services/compute/missing.svg")?
        .is_none());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn catalog_sync_adapter_populates_shared_verified_cache_and_blocks_traversal() -> TestResult {
    let dir = temp_dir("sync_cache");
    let catalog_dir = dir.join("icons_cache");
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><circle r="10"/></svg>"#;
    let out = sample_synced_catalog(svg)?;
    write_staged_catalog(&catalog_dir, &out)?;

    let shared_root = Arc::new(RwLock::new(Some(catalog_dir.clone())));
    let shared_assets = Arc::new(RwLock::new(None));
    let resolver = FsIconAssetResolver::from_shared_state(
        Arc::clone(&shared_root),
        Arc::clone(&shared_assets),
    );
    let sync_adapter = OfficialCatalogSyncAdapter::new(Some(catalog_dir.clone()), shared_root)
        .with_verified_assets(shared_assets);

    let loaded = sync_adapter
        .load_cached_catalog()?
        .ok_or("expected cached catalog")?;
    assert_eq!(loaded.svg_assets_count, 1);
    assert_eq!(resolver.asset_mode_str(), "with-assets");

    // Delete disk cache after reload -> resolver hits in-memory cache with 0 syscalls.
    fs::remove_dir_all(&catalog_dir)?;
    assert_eq!(
        resolver
            .resolve_svg_bytes("icons/services/compute/aws-lambda.svg")?
            .as_deref(),
        Some(&svg[..])
    );

    let err = resolver
        .resolve_svg_bytes("../secrets.svg")
        .err()
        .ok_or("expected path traversal rejection")?;
    assert_eq!(err.category, PortErrorCategory::PolicyDenied);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

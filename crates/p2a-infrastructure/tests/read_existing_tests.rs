//! Integration tests for zero-write `AppContainer::build_read_existing` (`ADR-013`, `SPEC.md §3.4`).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use p2a_adapters::catalog_sync::write_staged_catalog;
use p2a_application::ApplicationError;
use p2a_catalog::{
    compute_catalog_content_hash, SyncedCatalogOutput, GENERATED_CATALOG_SCHEMA_VERSION,
};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig, ReadExistingDbState};
use p2a_persistence::{SqliteRepository, CURRENT_DB_MIGRATION_VERSION};
use p2a_ports::{port_error_codes, PortErrorCategory, ProposalLifecyclePort, ProposalRecord};
use p2a_schema::catalog::{
    CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
};
use p2a_schema::{parse_yaml, CatalogEntryKind};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!(
        "p2a_infra_read_existing_{label}_{}_{nanos}",
        std::process::id()
    ))
}

fn read_existing_config(workspace_dir: PathBuf, db_path: PathBuf) -> AppContainerConfig {
    let mut cfg = AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir,
        db_path,
        ..P2aConfig::default()
    });
    cfg.use_embedded_catalog_only = true;
    cfg.disable_os_keyring = true;
    cfg
}

#[test]
fn build_read_existing_nonexistent_workspace_creates_zero_files(
) -> Result<(), Box<dyn std::error::Error>> {
    let base = unique_temp_dir("nonexistent");
    let workspace_dir = base.join("never_created_ws");
    let db_path = workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite");

    assert!(!base.exists());
    let container = AppContainer::build_read_existing(read_existing_config(
        workspace_dir.clone(),
        db_path.clone(),
    ))?;

    assert_eq!(container.db_state(), &ReadExistingDbState::NotInitialized);
    assert!(!container.is_db_ready());
    assert!(container.workspace_root().is_none());
    assert!(
        !base.exists(),
        "build_read_existing must not create parent dirs"
    );
    assert!(
        !workspace_dir.exists(),
        "build_read_existing must not create workspace dir"
    );
    assert!(
        !db_path.exists(),
        "build_read_existing must not create sqlite db"
    );
    assert!(
        !workspace_dir
            .join(".prompt2aws")
            .join(".approval_hmac_key")
            .exists(),
        "build_read_existing must not create .approval_hmac_key"
    );

    let docs = container.services().document_queries().list_documents()?;
    assert!(docs.is_empty());
    Ok(())
}

#[test]
fn build_read_existing_empty_dir_creates_no_db_or_hmac_key(
) -> Result<(), Box<dyn std::error::Error>> {
    let workspace_dir = unique_temp_dir("empty_dir");
    fs::create_dir_all(&workspace_dir)?;
    let db_path = workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite");

    let container = AppContainer::build_read_existing(read_existing_config(
        workspace_dir.clone(),
        db_path.clone(),
    ))?;

    assert_eq!(container.db_state(), &ReadExistingDbState::NotInitialized);
    assert!(container.workspace_root().is_some());
    assert!(!workspace_dir.join(".prompt2aws").exists());
    assert!(!db_path.exists());
    assert!(container
        .services()
        .document_queries()
        .list_documents()?
        .is_empty());
    let _ = fs::remove_dir_all(&workspace_dir);
    Ok(())
}

#[test]
fn build_read_existing_detects_v4_v5_migration_required_without_migrating(
) -> Result<(), Box<dyn std::error::Error>> {
    let workspace_dir = unique_temp_dir("v5_pending");
    let p2a_dir = workspace_dir.join(".prompt2aws");
    fs::create_dir_all(&p2a_dir)?;
    let db_path = p2a_dir.join("prompt2aws.sqlite");

    // Seed a v5 database.
    let sql = format!(
        "{}\n{}\n{}\n{}\n{}\nINSERT INTO schema_migrations (version, checksum, applied_at) VALUES (5, 'v5', 1700000000);",
        include_str!("../../p2a-persistence/migrations/0001_init.sql"),
        include_str!("../../p2a-persistence/migrations/0002_runtime_runs_updated_at.sql"),
        include_str!("../../p2a-persistence/migrations/0003_ai_chat_history.sql"),
        include_str!("../../p2a-persistence/migrations/0004_model_profiles.sql"),
        include_str!("../../p2a-persistence/migrations/0005_runtime_runs_document_fk.sql"),
    );
    SqliteRepository::seed_sql_batch_for_test(&db_path, &sql)?;

    let container = AppContainer::build_read_existing(read_existing_config(
        workspace_dir.clone(),
        db_path.clone(),
    ))?;

    assert_eq!(
        container.db_state(),
        &ReadExistingDbState::MigrationRequired {
            current: 5,
            expected: CURRENT_DB_MIGRATION_VERSION,
        }
    );
    assert!(!container.is_db_ready());
    assert!(!p2a_dir.join(".approval_hmac_key").exists());

    // Confirm DB was NOT upgraded and no backup was created.
    assert!(!db_path
        .with_extension(format!("sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION}"))
        .exists());
    let ver = SqliteRepository::probe_schema_version_read_only(&db_path)?;
    assert_eq!(ver, 5);

    // Fallback repository MUST surface PORT_MIGRATION_REQUIRED (NotConfigured, NOT InvalidInput).
    let list_err = container
        .services()
        .document_queries()
        .list_documents()
        .err()
        .ok_or("expected MigrationRequired error on list_documents")?;
    match list_err {
        ApplicationError::Port(pe) => {
            assert_eq!(pe.code, port_error_codes::MIGRATION_REQUIRED);
            assert_eq!(pe.category, PortErrorCategory::NotConfigured);
            assert_ne!(pe.category, PortErrorCategory::InvalidInput);
        }
        other => return Err(format!("expected ApplicationError::Port, got {other:?}").into()),
    }

    let _ = fs::remove_dir_all(&workspace_dir);
    Ok(())
}

#[test]
fn build_read_existing_detects_future_migration_version() -> Result<(), Box<dyn std::error::Error>>
{
    let workspace_dir = unique_temp_dir("future_v_next");
    let p2a_dir = workspace_dir.join(".prompt2aws");
    fs::create_dir_all(&p2a_dir)?;
    let db_path = p2a_dir.join("prompt2aws.sqlite");

    // Create a valid current DB then tag schema_migrations with CURRENT + 1.
    let writer = SqliteRepository::open(&db_path)?;
    drop(writer);
    let future_ver = CURRENT_DB_MIGRATION_VERSION + 1;
    SqliteRepository::seed_sql_batch_for_test(
        &db_path,
        &format!(
            "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES ({future_ver}, 'v_future', 1700000001);"
        ),
    )?;

    let container = AppContainer::build_read_existing(read_existing_config(
        workspace_dir.clone(),
        db_path.clone(),
    ))?;

    assert_eq!(
        container.db_state(),
        &ReadExistingDbState::FutureMigration {
            current: future_ver,
            expected: CURRENT_DB_MIGRATION_VERSION,
        }
    );
    assert!(!container.is_db_ready());

    // FutureMigration MUST map identically to PORT_MIGRATION_REQUIRED (NOT InvalidInput).
    let list_err = container
        .services()
        .document_queries()
        .list_documents()
        .err()
        .ok_or("expected MigrationRequired error for FutureMigration on list_documents")?;
    match list_err {
        ApplicationError::Port(pe) => {
            assert_eq!(pe.code, port_error_codes::MIGRATION_REQUIRED);
            assert_eq!(pe.category, PortErrorCategory::NotConfigured);
            assert_ne!(pe.category, PortErrorCategory::InvalidInput);
        }
        other => return Err(format!("expected ApplicationError::Port, got {other:?}").into()),
    }

    let _ = fs::remove_dir_all(&workspace_dir);
    Ok(())
}

#[test]
fn build_read_existing_reads_live_wal_commits_on_v6_workspace(
) -> Result<(), Box<dyn std::error::Error>> {
    let workspace_dir = unique_temp_dir("live_wal");
    let p2a_dir = workspace_dir.join(".prompt2aws");
    fs::create_dir_all(&p2a_dir)?;
    let db_path = p2a_dir.join("prompt2aws.sqlite");

    // Active writer opens v6 DB and writes doc + proposal into WAL without closing.
    let writer = SqliteRepository::open(&db_path)?;
    let mut doc = parse_yaml(include_str!(
        "../../../fixtures/schema/aws-workload-discovery.p2a.yaml"
    ))?;
    doc.meta.id = "doc_wal_live".to_string();
    doc.meta.title = "Live WAL Doc".to_string();
    let saved = writer.save_document(None, &doc, 200)?;

    writer.save_proposal(&ProposalRecord {
        run_id: "prop_wal_1".to_string(),
        target_document_id: "doc_wal_live".to_string(),
        document_id: Some("doc_wal_live".to_string()),
        is_pre_document_draft: false,
        kind: "mcp_proposal".to_string(),
        document_revision: saved.document_revision,
        fingerprint: saved.topology_fingerprint.clone(),
        engine_version: "mcp/1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({"actor": "mcp-agent:live"}),
        created_at_epoch_secs: 200,
        expires_at_epoch_secs: Some(9_999_999_999),
        updated_at_epoch_secs: Some(200),
    })?;

    let reader = AppContainer::build_read_existing(read_existing_config(
        workspace_dir.clone(),
        db_path.clone(),
    ))?;

    assert_eq!(
        reader.db_state(),
        &ReadExistingDbState::Ready {
            version: CURRENT_DB_MIGRATION_VERSION
        }
    );
    assert!(reader.is_db_ready());
    assert!(!p2a_dir.join(".approval_hmac_key").exists());

    let docs = reader.services().document_queries().list_documents()?;
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].id, "doc_wal_live");

    let proposals = reader
        .services()
        .proposal_workflow()
        .list_mcp_proposals_workspace(None, 200, 10)?;
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].proposal_id, "prop_wal_1");

    drop(writer);
    let _ = fs::remove_dir_all(&workspace_dir);
    Ok(())
}

fn build_test_cached_catalog(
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
            archive_sha256: "sha256:test-ro-archive".to_string(),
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
            asset: "icons/services/compute/aws-lambda.svg".to_string(),
            asset_dark: None,
        }],
    };
    catalog.content_hash = compute_catalog_content_hash(&catalog, &assets)?;
    Ok(SyncedCatalogOutput { catalog, assets })
}

#[test]
fn build_read_existing_reads_cached_catalog_on_disk_without_writing(
) -> Result<(), Box<dyn std::error::Error>> {
    let base = unique_temp_dir("ro_catalog_cache");
    let workspace_dir = base.join("ws");
    let db_path = workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite");
    let cache_dir = base.join("icons_cache");

    // 1. Missing cache dir -> reload_from_cache returns Ok(None) and creates zero files.
    let mut missing_cfg = AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: workspace_dir.clone(),
        db_path: db_path.clone(),
        catalog_dir: Some(cache_dir.clone()),
        ..P2aConfig::default()
    });
    missing_cfg.use_embedded_catalog_only = true;
    missing_cfg.disable_os_keyring = true;

    let ro_missing = AppContainer::build_read_existing(missing_cfg)?;
    assert!(ro_missing.services().catalog.reload_from_cache()?.is_none());
    assert!(!cache_dir.exists());
    assert!(!workspace_dir.exists());

    // 2. Seed valid cached catalog on disk, then verify ReadOnlyCatalogSyncGuard reads it cleanly.
    let synced = build_test_cached_catalog(
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"4\"/></svg>",
    )?;
    write_staged_catalog(&cache_dir, &synced)?;

    let mut cfg = AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: workspace_dir.clone(),
        db_path,
        catalog_dir: Some(cache_dir.clone()),
        ..P2aConfig::default()
    });
    cfg.use_embedded_catalog_only = true;
    cfg.disable_os_keyring = true;

    let ro = AppContainer::build_read_existing(cfg)?;
    let reloaded = ro
        .services()
        .catalog
        .reload_from_cache()?
        .ok_or("expected ReadOnlyCatalogSyncGuard to load cached catalog from disk")?;
    assert_eq!(reloaded.content_hash, synced.catalog.content_hash);
    assert_eq!(reloaded.asset_mode, "with-assets");
    assert_eq!(reloaded.svg_assets_count, 1);
    assert!(!workspace_dir.exists());

    // 3. Remote sync remains disabled on ReadExistingContainer.
    assert!(ro
        .services()
        .catalog
        .sync_official_icons(&p2a_ports::NeverCancelled)
        .is_err());

    // 4. Tampered cache on disk MUST fail verification rather than silently returning Ok(None).
    fs::write(
        cache_dir.join("icons/services/compute/aws-lambda.svg"),
        b"<svg>tampered</svg>",
    )?;
    assert!(ro.services().catalog.reload_from_cache().is_err());

    let _ = fs::remove_dir_all(&base);
    Ok(())
}

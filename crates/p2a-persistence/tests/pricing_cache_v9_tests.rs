//! SQLite v8 -> v9 migration idempotency and `SqlitePricingQuoteCacheRepo` TTL tests (Wave P2).

use std::path::PathBuf;

use p2a_persistence::{SqliteRepository, CURRENT_DB_MIGRATION_VERSION};
use p2a_ports::{DocumentReadPort, PriceQuote, PriceUnit, PricingQuoteCachePort};
use rusqlite::Connection;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_v9_pricing_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn sample_quote(price: f64, sku: &str) -> PriceQuote {
    PriceQuote {
        service_code: "AmazonEC2".to_string(),
        region: "us-east-1".to_string(),
        hourly_usd: price,
        monthly_usd_est: (price * 730.0 * 100.0).round() / 100.0,
        source: "aws-pricing-api-live".to_string(),
        effective_date: "2026-12-15".to_string(),
        unit: PriceUnit::PerHour,
        unit_price_usd: price,
        sku_code: Some(sku.to_string()),
        aws_description: "Linux t3.medium".to_string(),
    }
}

#[test]
fn migration_v8_to_v9_is_idempotent_preserves_data_and_writes_backup() -> TestResult {
    assert_eq!(CURRENT_DB_MIGRATION_VERSION, 9);
    let dir = temp_dir("mig_v8_v9");
    let db_path = dir.join("prompt2aws.sqlite");

    let base_doc = p2a_schema::canonicalize_document(&p2a_schema::parse_yaml(include_str!(
        "../../../fixtures/schema/aws-workload-discovery.p2a.yaml"
    ))?);
    let mut legacy_doc = base_doc.clone();
    legacy_doc.meta.id = "doc_v8".to_string();
    legacy_doc.meta.title = "Legacy V8".to_string();
    let doc_json = serde_json::to_string(&legacy_doc)?;

    {
        let conn = Connection::open(&db_path)?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        for sql in [
            include_str!("../migrations/0001_init.sql"),
            include_str!("../migrations/0002_runtime_runs_updated_at.sql"),
            include_str!("../migrations/0003_ai_chat_history.sql"),
            include_str!("../migrations/0004_model_profiles.sql"),
            include_str!("../migrations/0005_runtime_runs_document_fk.sql"),
            include_str!("../migrations/0006_unified_proposals_and_delete_receipts.sql"),
            include_str!("../migrations/0007_document_history_cursor.sql"),
            include_str!("../migrations/0008_model_profile_reasoning_controls.sql"),
        ] {
            conn.execute_batch(sql)?;
        }
        for v in 1..=8 {
            conn.execute(
                "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (?1, 'seed', 0)",
                rusqlite::params![v],
            )?;
        }
        conn.execute(
            "INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
             VALUES ('doc_v8', 'Legacy V8', 1, '1.2', 0, 'tfp', 'ffp', ?1, 100)",
            rusqlite::params![doc_json],
        )?;
    }

    let repo = SqliteRepository::open(&db_path)?;
    assert_eq!(repo.migration_version()?, 9);
    assert!(db_path.with_extension("sqlite.bak-pre-v9").is_file());
    assert!(repo.documents().get_document("doc_v8")?.is_some());
    repo.verify_integrity()?;
    drop(repo);

    // Reopen must be idempotent and keep document + v9 schema intact.
    let repo2 = SqliteRepository::open(&db_path)?;
    assert_eq!(repo2.migration_version()?, 9);
    repo2.verify_integrity()?;
    drop(repo2);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn sqlite_pricing_quote_cache_roundtrips_upserts_and_enforces_ttl() -> TestResult {
    let dir = temp_dir("cache_ttl");
    let db_path = dir.join("prompt2aws.sqlite");
    let repo = SqliteRepository::open(&db_path)?;
    let cache = repo.pricing_cache();

    // 1. Miss when empty
    assert!(cache
        .get_cached_quote("AmazonEC2", "us-east-1", "hash_a", 1000)?
        .is_none());

    // 2. Put + hit before expiry
    let q1 = sample_quote(0.0416, "SKU1");
    cache.put_cached_quote("AmazonEC2", "us-east-1", "hash_a", &q1, 1000, 86_400)?;
    let hit = cache
        .get_cached_quote("AmazonEC2", "us-east-1", "hash_a", 1000 + 3600)
        .ok()
        .flatten()
        .ok_or("expected cache hit before TTL")?;
    assert_eq!(hit.sku_code.as_deref(), Some("SKU1"));
    assert!((hit.unit_price_usd - 0.0416).abs() < 1e-9);

    // 3. Upsert overwrites existing key
    let q2 = sample_quote(0.055, "SKU2");
    cache.put_cached_quote("AmazonEC2", "us-east-1", "hash_a", &q2, 2000, 86_400)?;
    let hit2 = cache
        .get_cached_quote("AmazonEC2", "us-east-1", "hash_a", 2500)
        .ok()
        .flatten()
        .ok_or("expected updated cache hit")?;
    assert_eq!(hit2.sku_code.as_deref(), Some("SKU2"));
    assert!((hit2.unit_price_usd - 0.055).abs() < 1e-9);

    // 4. TTL expiry at fetched_at + ttl (inclusive)
    assert!(cache
        .get_cached_quote("AmazonEC2", "us-east-1", "hash_a", 2000 + 86_400)?
        .is_none());
    assert!(cache
        .get_cached_quote("AmazonEC2", "us-east-1", "hash_a", 2000 + 86_401)?
        .is_none());

    drop(cache);
    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

//! Persistence tests for legacy schema version snapshot compatibility and
//! `PortErrorCategory::NotSupported` error mapping (`WLP-7`).

use std::path::PathBuf;

use p2a_persistence::SqliteRepository;
use p2a_ports::{DocumentRepository, PortErrorCategory, VersionRepository};
use p2a_schema::{parse_yaml, CURRENT_SPEC_REVISION};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_wlp7_persist_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn version_snapshot_migrates_schema_1_1_and_maps_corrupt_or_future_to_not_supported(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("compat");
    let db_path = dir.join("prompt2aws.sqlite");
    let repo = SqliteRepository::open(&db_path)?;

    let doc = parse_yaml(GOLDEN_AWS)?;
    repo.save_document(None, &doc, 1_700_000_000)?;

    // Build a legacy schema 1.1 JSON snapshot with a legacy catalog_id.
    let mut legacy_val = serde_json::to_value(&doc)?;
    legacy_val["spec_revision"] = serde_json::json!("1.1");
    legacy_val["meta"]["catalog_ref"] = serde_json::json!({
        "catalog_id": "aws-official",
        "schema_version": 1,
        "content_hash": "sha256:legacy"
    });
    let legacy_json = serde_json::to_string(&legacy_val)?;

    // Build an unsupported future spec_revision (9.9) snapshot.
    let mut future_val = serde_json::to_value(&doc)?;
    future_val["spec_revision"] = serde_json::json!("9.9");
    let future_json = serde_json::to_string(&future_val)?;

    {
        let conn = rusqlite::Connection::open(&db_path)?;
        for (vid, json_str) in [
            ("ver_legacy_1_1", legacy_json.as_str()),
            ("ver_corrupt", "{not-valid-json"),
            ("ver_future_9_9", future_json.as_str()),
        ] {
            conn.execute(
                "INSERT INTO document_versions
                 (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
                 VALUES (?1, ?2, 0, NULL, 'web-user', 'test', 'tfp', 'ffp', ?3, 1700000001)",
                rusqlite::params![vid, &doc.meta.id, json_str],
            )?;
        }
    }

    // 1. Legacy 1.1 snapshot parses and migrates cleanly to current spec_revision.
    let legacy_snap = repo
        .get_version_snapshot(&doc.meta.id, "ver_legacy_1_1")?
        .ok_or("expected legacy snapshot")?;
    assert_eq!(legacy_snap.document.spec_revision, CURRENT_SPEC_REVISION);
    assert_eq!(legacy_snap.document.meta.id, doc.meta.id);
    assert_eq!(
        legacy_snap
            .document
            .meta
            .catalog_ref
            .as_ref()
            .map(|c| c.catalog_id.as_str()),
        Some("aws-icons")
    );

    // 2. Corrupt JSON snapshot returns PortErrorCategory::NotSupported with VERSION_SNAPSHOT_UNSUPPORTED.
    let corrupt_err = repo
        .get_version_snapshot(&doc.meta.id, "ver_corrupt")
        .err()
        .ok_or("expected corrupt snapshot to fail")?;
    assert_eq!(corrupt_err.category, PortErrorCategory::NotSupported);
    assert!(
        corrupt_err.message.contains("VERSION_SNAPSHOT_UNSUPPORTED"),
        "unexpected error message: {}",
        corrupt_err.message
    );

    // 3. Unsupported future spec_revision returns PortErrorCategory::NotSupported.
    let future_err = repo
        .get_version_snapshot(&doc.meta.id, "ver_future_9_9")
        .err()
        .ok_or("expected future snapshot to fail")?;
    assert_eq!(future_err.category, PortErrorCategory::NotSupported);
    assert!(
        future_err.message.contains("VERSION_SNAPSHOT_UNSUPPORTED"),
        "unexpected error message: {}",
        future_err.message
    );

    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

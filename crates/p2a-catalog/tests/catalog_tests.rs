use std::io::{Cursor, Write};

use p2a_catalog::{
    catalog_error_codes, discover_archive_url_from_html, parse_aws_icon_zip,
    parse_curated_rules_yaml, validate_archive_entry_path, verify_catalog_content_hash,
    ArchiveSyncOptions, CatalogAssetMode, CatalogError, CatalogOrigin, CatalogRegistry,
    ResolvedRule, EMBEDDED_CURATED_RULES_YAML,
};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn build_zip(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        for (name, content) in entries {
            writer.start_file(*name, opts)?;
            writer.write_all(content)?;
        }
        writer.finish()?;
    }
    Ok(buf.into_inner())
}

#[test]
fn parses_synthetic_aws_zip_deterministically_with_all_four_kinds_and_unmapped_resource(
) -> TestResult {
    let cat_svg = br##"<svg width="90px" height="90px" viewBox="0 0 90 90"><rect stroke="#879196" x="1" y="1" width="88" height="88"/><rect fill="#ED7100" x="5" y="5" width="80" height="80"/></svg>"##;
    let svc_s3_32 = br##"<svg viewBox="0 0 32 32"><rect fill="#3F8624"/></svg>"##;
    let svc_s3_64 = br##"<svg viewBox="0 0 64 64"><rect fill="#3F8624"/><circle r="10"/></svg>"##;
    let svc_new_64 = br##"<svg viewBox="0 0 64 64"><rect fill="#8C4FFF"/></svg>"##;
    let res_s3_light = br##"<svg viewBox="0 0 48 48"><path d="M0 0"/></svg>"##;
    let res_s3_dark = br##"<svg viewBox="0 0 48 48"><path d="M1 1"/></svg>"##;
    let res_unmapped = br##"<svg viewBox="0 0 48 48"><path d="M2 2"/></svg>"##;
    let grp_vpc_light = br##"<svg viewBox="0 0 32 32"><rect/></svg>"##;
    let grp_vpc_dark = br##"<svg viewBox="0 0 32 32"><rect fill="#fff"/></svg>"##;

    let entries_a: Vec<(&str, &[u8])> = vec![
        ("__MACOSX/ignored.svg", b"<svg/>"),
        ("Architecture-Service-Icons_07312026/Arch_Storage/32/Arch_Amazon-Simple-Storage-Service_32.png", b"PNG"),
        ("Category-Icons_07312026/Arch-Category_64/Arch-Category_Storage_64.svg", cat_svg),
        ("Architecture-Service-Icons_07312026/Arch_Storage/32/Arch_Amazon-Simple-Storage-Service_32.svg", svc_s3_32),
        ("Architecture-Service-Icons_07312026/Arch_Storage/64/Arch_Amazon-Simple-Storage-Service_64.svg", svc_s3_64),
        ("Architecture-Service-Icons_07312026/Arch_Compute/64/Arch_AWS-Brand-New-Service_64.svg", svc_new_64),
        ("Resource-Icons_07312026/Res_Storage/Res_Amazon-Simple-Storage-Service_Bucket_48_Light.svg", res_s3_light),
        ("Resource-Icons_07312026/Res_Storage/Res_Amazon-Simple-Storage-Service_Bucket_48_Dark.svg", res_s3_dark),
        ("Resource-Icons_07312026/Res_General-Icons/Res_Users_48_Light.svg", res_unmapped),
        ("Architecture-Group-Icons_07312026/Virtual-private-cloud-VPC_32.svg", grp_vpc_light),
        ("Architecture-Group-Icons_07312026/Virtual-private-cloud-VPC_32_Dark.svg", grp_vpc_dark),
    ];

    // Reversed order must produce byte-identical catalog and content_hash.
    let mut entries_b = entries_a.clone();
    entries_b.reverse();

    let zip_a = build_zip(&entries_a)?;
    let zip_b = build_zip(&entries_b)?;

    let opts = ArchiveSyncOptions {
        archive_url: Some("https://d1.awsstatic.com/Icon-package_07312026.zip".to_string()),
        retrieved_at: Some("2026-12-01T00:00:00Z".to_string()),
        ..ArchiveSyncOptions::default()
    };

    let out_a = parse_aws_icon_zip(&zip_a, &opts)?;
    let out_b = parse_aws_icon_zip(&zip_b, &opts)?;

    assert_eq!(out_a.catalog.content_hash, out_b.catalog.content_hash);
    assert_eq!(
        out_a.catalog.source.release_date.as_deref(),
        Some("2026-07-31")
    );
    assert_eq!(out_a.catalog.counts.categories, 1);
    assert_eq!(out_a.catalog.counts.services, 2);
    assert_eq!(out_a.catalog.counts.resources, 2);
    assert_eq!(out_a.catalog.counts.groups, 1);

    // Content hash verifies cleanly against assets + metadata
    verify_catalog_content_hash(&out_a.catalog, &out_a.assets)?;

    // Category SVG border stripped & cropped
    let cleaned_cat = out_a
        .assets
        .get("icons/categories/storage.svg")
        .ok_or("missing cleaned category svg")?;
    let cleaned_str = std::str::from_utf8(cleaned_cat)?;
    assert!(!cleaned_str.contains("#879196"));
    assert!(cleaned_str.contains("viewBox=\"5 5 80 80\""));

    // Largest service SVG (64) won over 32, and acronym S3 derived
    let s3_bytes = out_a
        .assets
        .get("icons/services/storage/amazon-simple-storage-service.svg")
        .ok_or("missing s3 svg")?;
    assert_eq!(s3_bytes.as_slice(), svc_s3_64);

    // Registry resolves curated vs fallback and preserves unmapped resource
    let rules = parse_curated_rules_yaml(EMBEDDED_CURATED_RULES_YAML)?;
    let registry = CatalogRegistry::from_parts(
        out_a.catalog,
        rules,
        CatalogAssetMode::FullSvgPack,
        CatalogOrigin::InMemoryArchive,
    )?;

    let s3 = registry
        .resolve_alias("s3")
        .ok_or("alias s3 should resolve")?;
    assert_eq!(s3.id, "service:storage:amazon-simple-storage-service");
    assert_eq!(s3.aka.as_deref(), Some("S3"));
    assert!(matches!(
        registry.rule_for(&s3.id),
        Some(ResolvedRule::Curated(_))
    ));

    // Unmapped resource (`resource:general-icons:users`) retained with service_entry_id = None
    let users = registry
        .get("resource:general-icons:users")
        .ok_or("unmapped resource must still be kept")?;
    assert!(users.service_entry_id.is_none());

    // Newly added AWS service without curated rule renders via Fallback and shows in coverage report
    let new_svc_id = "service:compute:aws-brand-new-service";
    assert!(matches!(
        registry.rule_for(new_svc_id),
        Some(ResolvedRule::Fallback(fb)) if fb.capabilities.can_render
    ));
    let coverage = registry.rule_coverage();
    assert!(coverage.partial_rule_coverage);
    assert!(coverage
        .uncovered_service_ids
        .contains(&new_svc_id.to_string()));

    Ok(())
}

#[test]
fn rejects_windows_and_posix_zip_path_traversal_and_limits() -> TestResult {
    for bad in [
        "../evil.svg",
        "Category-Icons/../../evil.svg",
        r"Category-Icons\evil.svg",
        r"C:\Windows\evil.svg",
        "D:/evil.svg",
        r"\\server\share\evil.svg",
        "/etc/passwd.svg",
        "foo\0bar.svg",
    ] {
        let err = validate_archive_entry_path(bad);
        assert!(
            matches!(err, Err(CatalogError::UnsafeArchivePath { .. })),
            "expected UnsafeArchivePath for '{bad}'"
        );
    }

    // ZIP bomb / single-entry size limit
    let big_svg = vec![b'a'; 4096];
    let zip_bytes = build_zip(&[(
        "Architecture-Service-Icons/Arch_Compute/64/Arch_AWS-Lambda_64.svg",
        &big_svg,
    )])?;
    let strict_opts = ArchiveSyncOptions {
        max_single_svg_bytes: 1024,
        ..ArchiveSyncOptions::default()
    };
    let err = parse_aws_icon_zip(&zip_bytes, &strict_opts);
    assert!(matches!(
        err,
        Err(CatalogError::ArchiveLimitExceeded { .. })
    ));
    assert_eq!(
        err.err().map(|e| e.code()),
        Some(catalog_error_codes::ARCHIVE_LIMIT_EXCEEDED)
    );

    // Duplicate entry ID inside archive
    let dup_zip = build_zip(&[
        (
            "Architecture-Group-Icons/Virtual-private-cloud-VPC_32.svg",
            b"<svg/>",
        ),
        (
            "Architecture-Group-Icons/sub/Virtual-private-cloud-VPC_48.svg",
            b"<svg/>",
        ),
    ])?;
    let dup_err = parse_aws_icon_zip(&dup_zip, &ArchiveSyncOptions::default());
    assert!(matches!(
        dup_err,
        Err(CatalogError::DuplicateEntryId { .. })
    ));

    Ok(())
}

#[test]
fn embedded_baseline_loads_cleanly_declares_metadata_only_and_suggests_typos() -> TestResult {
    let registry = CatalogRegistry::load_embedded_baseline()?;
    assert_eq!(registry.asset_mode(), CatalogAssetMode::MetadataOnly);
    assert_eq!(registry.origin(), &CatalogOrigin::Embedded);

    let s3_hits = registry.search("s3", 5);
    assert!(!s3_hits.is_empty());
    assert_eq!(
        s3_hits[0].id,
        "service:storage:amazon-simple-storage-service"
    );

    let suggestions = registry.suggest_similar("service:compute:aws-lambdaa", 3);
    assert!(suggestions.contains(&"service:compute:aws-lambda".to_string()));

    let html = r#"<a href="https://d1.awsstatic.com/onedam/Icon-package_04302026.zip">old</a>
                  <a href="https://d1.awsstatic.com/onedam/Icon-package_07312026.zip">new</a>"#;
    let url = discover_archive_url_from_html(html)?;
    assert!(url.contains("07312026"));

    Ok(())
}

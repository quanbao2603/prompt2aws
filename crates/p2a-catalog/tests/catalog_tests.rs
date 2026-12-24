#[cfg(feature = "archive")]
use std::io::{Cursor, Write};

use p2a_catalog::{
    catalog_error_codes, clean_category_svg, discover_aws_icon_archive_url,
    is_non_aws_external_tool, release_date_from_url, validate_archive_entry_path, CatalogAssetMode,
    CatalogError, CatalogRegistry,
};
#[cfg(feature = "archive")]
use p2a_catalog::{
    parse_aws_icon_zip, service_acronym, ArchiveParseOptions, ArchiveProvenance, ResolvedRule,
    RuleCoverageStatus,
};
#[cfg(feature = "archive")]
use zip::write::SimpleFileOptions;
#[cfg(feature = "archive")]
use zip::ZipWriter;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[cfg(feature = "archive")]
const SAMPLE_CATEGORY_SVG: &str = r##"<svg width="90px" height="90px" viewBox="0 0 90 90"><rect x="1" y="1" width="88" height="88" stroke="#879196" fill="none"/><rect x="5" y="5" width="80" height="80" fill="#ED7100"/></svg>"##;
#[cfg(feature = "archive")]
const SAMPLE_SVG_SMALL: &str = r#"<svg viewBox="0 0 32 32"><circle cx="16" cy="16" r="10"/></svg>"#;
const SAMPLE_SVG_LARGE: &str = r#"<svg viewBox="0 0 64 64"><circle cx="32" cy="32" r="24"/></svg>"#;
#[cfg(feature = "archive")]
const SAMPLE_SVG_DARK: &str =
    r##"<svg viewBox="0 0 48 48"><rect width="48" height="48" fill="#111"/></svg>"##;

#[cfg(feature = "archive")]
fn build_zip(
    entries: &[(&str, &[u8], Option<u32>)],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (name, data, unix_mode) in entries {
            let mut opts = SimpleFileOptions::default();
            if let Some(mode) = unix_mode {
                opts = opts.unix_permissions(*mode);
            }
            writer.start_file(*name, opts)?;
            writer.write_all(data)?;
        }
        writer.finish()?;
    }
    Ok(cursor.into_inner())
}

#[cfg(feature = "archive")]
#[test]
fn parses_synthetic_aws_zip_deterministically_and_preserves_unmapped_resources() -> TestResult {
    let entries_a: Vec<(&str, &[u8], Option<u32>)> = vec![
        (
            "Category-Icons_07312026/Arch-Category_64/Arch-Category_Compute_64.svg",
            SAMPLE_CATEGORY_SVG.as_bytes(),
            None,
        ),
        (
            "Architecture-Service-Icons_07312026/Arch_Storage/32/Arch_Amazon-Simple-Storage-Service_32.svg",
            SAMPLE_SVG_SMALL.as_bytes(),
            None,
        ),
        (
            "Architecture-Service-Icons_07312026/Arch_Storage/64/Arch_Amazon-Simple-Storage-Service_64.svg",
            SAMPLE_SVG_LARGE.as_bytes(),
            None,
        ),
        (
            "Architecture-Service-Icons_07312026/Arch_Compute/64/Arch_Amazon-Elastic-Compute-Cloud_64.svg",
            SAMPLE_SVG_LARGE.as_bytes(),
            None,
        ),
        (
            "Architecture-Service-Icons_07312026/Arch_Compute/64/Arch_AWS-Brand-New-Service_64.svg",
            SAMPLE_SVG_LARGE.as_bytes(),
            None,
        ),
        (
            "Resource-Icons_07312026/Res_Storage/Res_Amazon-Simple-Storage-Service_Bucket_48_Light.svg",
            SAMPLE_SVG_LARGE.as_bytes(),
            None,
        ),
        (
            "Resource-Icons_07312026/Res_Storage/Res_Amazon-Simple-Storage-Service_Bucket_48_Dark.svg",
            SAMPLE_SVG_DARK.as_bytes(),
            None,
        ),
        // Resource with no matching service must STILL be kept (service_entry_id = None)
        (
            "Resource-Icons_07312026/Res_General-Icons/Res_Custom-Orphan-Gadget_48_Light.svg",
            SAMPLE_SVG_SMALL.as_bytes(),
            None,
        ),
        // PNG and macOS junk must be ignored
        ("__MACOSX/ignored.svg", SAMPLE_SVG_SMALL.as_bytes(), None),
        (
            "Architecture-Service-Icons_07312026/Arch_Compute/64/Arch_Amazon-EC2_64.png",
            b"fake-png",
            None,
        ),
        (
            "Architecture-Group-Icons_07312026/Virtual-private-cloud-VPC_32.svg",
            SAMPLE_SVG_SMALL.as_bytes(),
            None,
        ),
        (
            "Architecture-Group-Icons_07312026/Virtual-private-cloud-VPC_32_Dark.svg",
            SAMPLE_SVG_DARK.as_bytes(),
            None,
        ),
    ];

    let mut entries_reversed = entries_a.clone();
    entries_reversed.reverse();

    let zip_a = build_zip(&entries_a)?;
    let zip_b = build_zip(&entries_reversed)?;

    let prov = ArchiveProvenance {
        page_url: None,
        archive_url: Some("https://d1.awsstatic.com/Icon-package_07312026.abc.zip".to_string()),
        retrieved_at: Some("2026-12-02T00:00:00Z".to_string()),
    };

    let out_a = parse_aws_icon_zip(&zip_a, prov.clone(), ArchiveParseOptions::default())?;
    let out_b = parse_aws_icon_zip(&zip_b, prov, ArchiveParseOptions::default())?;

    // Determinism regardless of ZIP member order
    assert_eq!(out_a.catalog.content_hash, out_b.catalog.content_hash);
    assert_eq!(
        out_a.catalog.source.release_date.as_deref(),
        Some("2026-07-31")
    );
    assert_eq!(out_a.catalog.counts.categories, 1);
    assert_eq!(out_a.catalog.counts.services, 3);
    assert_eq!(out_a.catalog.counts.resources, 2);
    assert_eq!(out_a.catalog.counts.groups, 1);

    // Category SVG border stripped & viewBox cropped
    let cat_svg = out_a
        .assets
        .get("icons/categories/compute.svg")
        .ok_or("missing cleaned category SVG")?;
    let cat_text = std::str::from_utf8(cat_svg)?;
    assert!(!cat_text.contains("#879196"));
    assert!(cat_text.contains(r#"viewBox="5 5 80 80""#));

    // Largest service SVG (64) chosen over 32
    let s3_svg = out_a
        .assets
        .get("icons/services/storage/amazon-simple-storage-service.svg")
        .ok_or("missing S3 svg")?;
    assert_eq!(s3_svg.as_slice(), SAMPLE_SVG_LARGE.as_bytes());

    // Acronyms derived accurately
    assert_eq!(
        service_acronym("Amazon Simple Storage Service").as_deref(),
        Some("S3")
    );
    assert_eq!(
        service_acronym("Amazon Elastic Compute Cloud").as_deref(),
        Some("EC2")
    );

    // Unmapped resource preserved with service_entry_id = None
    let orphan = out_a
        .catalog
        .icons
        .iter()
        .find(|i| i.id == "resource:general-icons:custom-orphan-gadget")
        .ok_or("orphan resource should be preserved")?;
    assert_eq!(orphan.service_entry_id, None);

    // Mapped resource resolved to canonical service entry_id + dark asset
    let bucket = out_a
        .catalog
        .icons
        .iter()
        .find(|i| i.id == "resource:storage:amazon-simple-storage-service-bucket")
        .ok_or("bucket resource missing")?;
    assert_eq!(
        bucket.service_entry_id.as_deref(),
        Some("service:storage:amazon-simple-storage-service")
    );
    assert!(bucket.asset_dark.is_some());

    // Curated vs Fallback rule resolution on newly discovered AWS service
    let rules =
        CatalogRegistry::parse_curated_rules_yaml(p2a_catalog::EMBEDDED_CURATED_RULES_YAML)?;
    let registry = CatalogRegistry::from_parts(out_a.catalog, rules, CatalogAssetMode::WithAssets)?;
    assert!(registry.asset_mode().supports_offline_rendering());
    assert_eq!(
        registry.coverage_status(),
        RuleCoverageStatus::PartialRuleCoverage
    );
    assert!(registry
        .uncovered_service_ids()
        .contains(&"service:compute:aws-brand-new-service".to_string()));
    assert!(matches!(
        registry.rule_for("service:storage:amazon-simple-storage-service"),
        ResolvedRule::Curated(_)
    ));
    assert!(matches!(
        registry.rule_for("service:compute:aws-brand-new-service"),
        ResolvedRule::Fallback(_)
    ));

    Ok(())
}

#[test]
fn rejects_windows_and_unix_path_traversal() -> TestResult {
    for bad in [
        "../evil.svg",
        "Architecture-Service-Icons/../../evil.svg",
        r"Architecture-Service-Icons\Arch_Compute\a.svg",
        r"C:\Windows\System32\evil.svg",
        "c:/evil.svg",
        r"\\server\share\evil.svg",
        "/etc/passwd.svg",
        "bad\0null.svg",
    ] {
        let res = validate_archive_entry_path(bad);
        assert!(
            matches!(res, Err(CatalogError::Archive { code, .. }) if code == catalog_error_codes::PATH_TRAVERSAL),
            "expected PATH_TRAVERSAL for '{bad}'"
        );
    }
    Ok(())
}

#[cfg(feature = "archive")]
#[test]
fn rejects_zip_symlinks() -> TestResult {
    // Unix symlink entry inside ZIP must be rejected
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        writer.add_symlink(
            "Architecture-Service-Icons/Arch_Compute/64/Arch_AWS-Lambda_64.svg",
            "/etc/passwd",
            SimpleFileOptions::default(),
        )?;
        writer.finish()?;
    }
    let symlink_zip = cursor.into_inner();
    let err = parse_aws_icon_zip(
        &symlink_zip,
        ArchiveProvenance::default(),
        ArchiveParseOptions::default(),
    );
    assert!(matches!(
        err,
        Err(CatalogError::Archive { code, .. }) if code == catalog_error_codes::PATH_TRAVERSAL
    ));
    Ok(())
}

#[cfg(feature = "archive")]
#[test]
fn rejects_zip_bomb_and_duplicate_ids() -> TestResult {
    let huge = vec![b'a'; 2048];
    let zip = build_zip(&[(
        "Architecture-Service-Icons/Arch_Compute/64/Arch_AWS-Lambda_64.svg",
        &huge,
        None,
    )])?;
    let tight = ArchiveParseOptions {
        max_entries: 10,
        max_single_svg_bytes: 512,
        max_total_svg_bytes: 1024,
    };
    let err = parse_aws_icon_zip(&zip, ArchiveProvenance::default(), tight);
    assert!(matches!(
        err,
        Err(CatalogError::Archive { code, .. }) if code == catalog_error_codes::ZIP_BOMB_LIMIT
    ));

    // Duplicate same-size service entry must fail
    let dup_zip = build_zip(&[
        (
            "Architecture-Service-Icons/Arch_Compute/64/Arch_AWS-Lambda_64.svg",
            SAMPLE_SVG_LARGE.as_bytes(),
            None,
        ),
        (
            "Architecture-Service-Icons/Arch_Compute/alt/Arch_AWS-Lambda_64.svg",
            SAMPLE_SVG_LARGE.as_bytes(),
            None,
        ),
    ])?;
    let dup_err = parse_aws_icon_zip(
        &dup_zip,
        ArchiveProvenance::default(),
        ArchiveParseOptions::default(),
    );
    assert!(matches!(
        dup_err,
        Err(CatalogError::DuplicateEntryId { code, .. }) if code == catalog_error_codes::DUPLICATE_ENTRY_ID
    ));
    Ok(())
}

#[test]
fn embedded_registry_is_metadata_only_and_supports_alias_search_and_fuzzy_suggestions() -> TestResult
{
    let registry = CatalogRegistry::from_embedded()?;
    assert_eq!(registry.asset_mode(), CatalogAssetMode::MetadataOnly);
    assert!(!registry.asset_mode().supports_offline_rendering());

    let s3 = registry
        .resolve_alias("s3")
        .ok_or("s3 alias should resolve")?;
    assert_eq!(s3.id, "service:storage:amazon-simple-storage-service");

    let search_hits = registry.search("neptune", 5);
    assert_eq!(search_hits.len(), 1);
    assert_eq!(search_hits[0].id, "service:databases:amazon-neptune");

    let suggestions = registry.suggest_similar("service:compute:aws-lambdaa", 3);
    assert!(suggestions
        .iter()
        .any(|s| s == "service:compute:aws-lambda"));

    // HTML discovery & release date helper
    let html = r#"<a href="https://d1.awsstatic.com/Icon-package_07312026.abc.zip">Download</a>"#;
    assert_eq!(
        discover_aws_icon_archive_url(html).as_deref(),
        Some("https://d1.awsstatic.com/Icon-package_07312026.abc.zip")
    );
    assert_eq!(
        release_date_from_url("https://d1.awsstatic.com/Icon-package_07312026.abc.zip").as_deref(),
        Some("2026-07-31")
    );

    // SVG clean passes non-category SVGs through unchanged
    assert_eq!(
        clean_category_svg(SAMPLE_SVG_LARGE.as_bytes()),
        SAMPLE_SVG_LARGE.as_bytes()
    );
    Ok(())
}

#[test]
fn resolve_smart_and_alias_handle_all_18_workload_discovery_services_across_embedded_and_synced_catalogs(
) -> TestResult {
    let embedded = CatalogRegistry::from_embedded()?;

    // Build a synthetic catalog mirroring the full official 810-icon synced AWS catalog where
    // category names differ (`security-identity-compliance`, `management-governance`, `app-integration`)
    // and where extra resource icons (like S3 Bucket) coexist alongside core services.
    let mut synced_catalog = embedded.catalog().clone();
    for icon in &mut synced_catalog.icons {
        match icon.category.as_deref() {
            Some("security-identity") => {
                icon.category = Some("security-identity-compliance".to_string());
                icon.id = icon
                    .id
                    .replace(":security-identity:", ":security-identity-compliance:");
                icon.asset = icon
                    .asset
                    .replace("/security-identity/", "/security-identity-compliance/");
            }
            Some("management-tools") => {
                icon.category = Some("management-governance".to_string());
                icon.id = icon
                    .id
                    .replace(":management-tools:", ":management-governance:");
                icon.asset = icon
                    .asset
                    .replace("/management-tools/", "/management-governance/");
            }
            Some("application-integration") => {
                icon.category = Some("app-integration".to_string());
                icon.id = icon
                    .id
                    .replace(":application-integration:", ":app-integration:");
                icon.asset = icon
                    .asset
                    .replace("/application-integration/", "/app-integration/");
            }
            _ => {}
        }
    }
    // Add a resource entry `"Bucket"` that coexists with S3 to verify Service-over-Resource tie-break.
    synced_catalog
        .icons
        .push(p2a_schema::catalog::CatalogIconEntry {
            id: "resource:storage:amazon-simple-storage-service-bucket".to_string(),
            kind: p2a_schema::CatalogEntryKind::Resource,
            name: "Bucket".to_string(),
            full_name: Some("Amazon Simple Storage Service Bucket".to_string()),
            slug: "amazon-simple-storage-service-bucket".to_string(),
            category: Some("storage".to_string()),
            service_entry_id: Some("service:storage:amazon-simple-storage-service".to_string()),
            aka: None,
            asset: "icons/resources/storage/amazon-simple-storage-service-bucket.svg".to_string(),
            asset_dark: None,
        });

    let rules =
        CatalogRegistry::parse_curated_rules_yaml(p2a_catalog::EMBEDDED_CURATED_RULES_YAML)?;
    let synced = CatalogRegistry::from_parts(synced_catalog, rules, CatalogAssetMode::WithAssets)?;

    // Verify resolve_alias falls back to tail slug when curated alias category != synced catalog category.
    assert_eq!(
        synced.resolve_alias("waf").map(|e| e.id.as_str()),
        Some("service:security-identity-compliance:aws-waf")
    );
    assert_eq!(
        synced.resolve_alias("cognito").map(|e| e.id.as_str()),
        Some("service:security-identity-compliance:amazon-cognito")
    );
    assert_eq!(
        synced.resolve_alias("config").map(|e| e.id.as_str()),
        Some("service:management-governance:aws-config")
    );
    assert_eq!(
        synced.resolve_alias("appsync").map(|e| e.id.as_str()),
        Some("service:app-integration:aws-appsync")
    );
    assert_eq!(
        synced.resolve_alias("sdk").map(|e| e.id.as_str()),
        Some("service:developer-tools:aws-tools-and-sdks")
    );
    assert_eq!(
        synced
            .resolve_alias("container-image")
            .map(|e| e.id.as_str()),
        Some("resource:containers:amazon-elastic-container-registry-image")
    );
    assert_eq!(
        synced
            .resolve_alias("cost-and-usage-report")
            .map(|e| e.id.as_str()),
        Some("service:cloud-financial-management:aws-cost-and-usage-report")
    );

    // All 18 AWS Workload Discovery services & resources must resolve cleanly by label alone
    // (and with stale/hallucinated entry_id/slug) against BOTH embedded and synced catalogs.
    let cases: &[(&str, Option<&str>, Option<&str>, &str)] = &[
        (
            "Amazon S3 bucket WebUIBucket",
            None,
            None,
            "amazon-simple-storage-service",
        ),
        ("AWS Lambda Gremlin Resolver", None, None, "aws-lambda"),
        (
            "Amazon DynamoDB Settings table",
            Some("service:databases:aws-dynamodb"),
            Some("dynamodb"),
            "amazon-dynamodb",
        ),
        (
            "AWS Cost & Usage Report (CUR)",
            None,
            Some("cost_and_usage_report"),
            "aws-cost-and-usage-report",
        ),
        ("AWS SDK", None, None, "aws-tools-and-sdks"),
        (
            "AWS Config",
            Some("service:management-tools:aws-config"),
            Some("config"),
            "aws-config",
        ),
        (
            "AWS WAF",
            Some("service:security-identity:aws-waf"),
            Some("waf"),
            "aws-waf",
        ),
        (
            "AWS AppSync",
            Some("service:application-integration:aws-appsync"),
            Some("appsync"),
            "aws-appsync",
        ),
        (
            "Amazon Cognito",
            Some("service:security-identity:amazon-cognito"),
            None,
            "amazon-cognito",
        ),
        ("AWS Amplify", None, None, "aws-amplify"),
        ("AWS CodeBuild", None, None, "aws-codebuild"),
        ("Amazon Neptune", None, None, "amazon-neptune"),
        (
            "Amazon OpenSearch Service",
            None,
            Some("opensearch_service"),
            "amazon-opensearch-service",
        ),
        ("AWS Fargate", None, None, "aws-fargate"),
        (
            "Amazon Elastic Container Registry",
            None,
            None,
            "amazon-elastic-container-registry",
        ),
        ("Amazon Athena", None, None, "amazon-athena"),
        ("Users", None, None, "users"),
        (
            "Container image",
            None,
            None,
            "amazon-elastic-container-registry-image",
        ),
    ];
    assert_eq!(cases.len(), 18);

    for &(label, entry_id, slug, expected_slug) in cases {
        let emb_hit = embedded
            .resolve_smart(entry_id, slug, label)
            .ok_or_else(|| format!("embedded resolve_smart failed for '{label}'"))?;
        assert_eq!(
            emb_hit.slug, expected_slug,
            "embedded mismatch for '{label}'"
        );

        let sync_hit = synced
            .resolve_smart(entry_id, slug, label)
            .ok_or_else(|| format!("synced resolve_smart failed for '{label}'"))?;
        assert_eq!(
            sync_hit.slug, expected_slug,
            "synced mismatch for '{label}'"
        );

        // Label-only resolution (no entry_id/slug) must also succeed on both catalogs.
        let emb_label_hit = embedded
            .resolve_smart(None, None, label)
            .ok_or_else(|| format!("embedded label-only resolve_smart failed for '{label}'"))?;
        assert_eq!(
            emb_label_hit.slug, expected_slug,
            "embedded label-only mismatch for '{label}'"
        );

        let sync_label_hit = synced
            .resolve_smart(None, None, label)
            .ok_or_else(|| format!("synced label-only resolve_smart failed for '{label}'"))?;
        assert_eq!(
            sync_label_hit.slug, expected_slug,
            "synced label-only mismatch for '{label}'"
        );
    }

    // Explicit resource queries prefer Resource over Service; unrelated labels return None.
    assert_eq!(
        embedded
            .resolve_smart(None, None, "Amazon VPC NAT Gateway")
            .map(|e| e.slug.as_str()),
        Some("amazon-vpc-nat-gateway")
    );
    assert_eq!(
        embedded
            .resolve_smart(None, None, "VPC Endpoint")
            .map(|e| e.slug.as_str()),
        Some("amazon-vpc-endpoints")
    );
    assert_eq!(
        embedded
            .resolve_smart(None, None, "ECR Container Image")
            .map(|e| e.slug.as_str()),
        Some("amazon-elastic-container-registry-image")
    );
    assert_eq!(
        embedded.resolve_smart(None, None, "Custom On-Prem ERP"),
        None
    );

    Ok(())
}

#[test]
fn resolve_smart_with_subtitle_disambiguates_container_image_over_ecr_service() -> TestResult {
    let embedded = CatalogRegistry::from_embedded()?;

    // AI emitted ECR service entry_id/slug + label, with subtitle "Container image" -> MUST resolve
    // to the Container image resource icon instead of staying on the orange ECR service icon!
    let hit = embedded
        .resolve_smart_with_subtitle(
            Some("service:containers:amazon-elastic-container-registry"),
            Some("amazon-elastic-container-registry"),
            "Amazon Elastic Container Registry",
            Some("Container image"),
        )
        .ok_or("expected Container image resource resolution")?;
    assert_eq!(
        hit.id,
        "resource:containers:amazon-elastic-container-registry-image"
    );
    assert_eq!(hit.kind, p2a_schema::CatalogEntryKind::Resource);

    // Label "Container image" with ECR service entry_id must also resolve to the resource icon.
    let label_hit = embedded
        .resolve_smart(
            Some("service:containers:amazon-elastic-container-registry"),
            Some("amazon-elastic-container-registry"),
            "Container image",
        )
        .ok_or("expected label Container image resolution")?;
    assert_eq!(
        label_hit.id,
        "resource:containers:amazon-elastic-container-registry-image"
    );

    // Subtitle "ECR image" also resolves to the Container image resource icon.
    let ecr_img_hit = embedded
        .resolve_smart_with_subtitle(
            Some("service:containers:amazon-elastic-container-registry"),
            Some("amazon-elastic-container-registry"),
            "Amazon ECR",
            Some("ECR image"),
        )
        .ok_or("expected ECR image subtitle resolution")?;
    assert_eq!(
        ecr_img_hit.id,
        "resource:containers:amazon-elastic-container-registry-image"
    );

    // Regular ECR node without Container image subtitle stays on the ECR service icon.
    let plain_ecr = embedded
        .resolve_smart_with_subtitle(
            Some("service:containers:amazon-elastic-container-registry"),
            Some("amazon-elastic-container-registry"),
            "Amazon Elastic Container Registry",
            Some("App Repository"),
        )
        .ok_or("expected plain ECR service resolution")?;
    assert_eq!(
        plain_ecr.id,
        "service:containers:amazon-elastic-container-registry"
    );

    Ok(())
}

#[test]
fn curated_metadata_provides_semantic_tags_short_labels_and_descriptions() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;

    // Every curated service/resource in rules.curated.yaml must carry canonical metadata.
    assert!(!registry.rules().services.is_empty());
    for (entry_id, rule) in &registry.rules().services {
        assert!(
            !rule.semantic_tags.is_empty(),
            "curated rule '{entry_id}' must define semantic_tags"
        );
        assert!(
            rule.short_label
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "curated rule '{entry_id}' must define short_label"
        );
        assert!(
            rule.description
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty() && !s.contains('\n')),
            "curated rule '{entry_id}' must define a crisp 1-line description"
        );
    }

    // Helper queries on CatalogRegistry.
    assert!(registry.has_semantic_tag("service:databases:amazon-rds", "database"));
    assert!(registry.has_semantic_tag("service:databases:amazon-rds", "DATABASE"));
    assert!(registry.has_semantic_tag("service:databases:amazon-rds", "stateful"));
    assert!(!registry.has_semantic_tag("service:databases:amazon-rds", "queue"));
    assert!(registry.has_semantic_tag(
        "service:application-integration:amazon-simple-queue-service",
        "queue"
    ));
    assert!(registry.has_semantic_tag(
        "resource:networking-content-delivery:amazon-vpc-nat-gateway",
        "private-egress"
    ));
    assert!(!registry.has_semantic_tag(
        "resource:networking-content-delivery:amazon-vpc-internet-gateway",
        "private-egress"
    ));
    assert_eq!(
        registry.short_label("service:storage:amazon-simple-storage-service"),
        Some("S3")
    );
    assert!(registry
        .service_description("service:compute:aws-lambda")
        .is_some_and(|d| d.contains("Serverless compute")));
    assert!(!registry
        .semantic_tags_for("service:compute:aws-lambda")
        .is_empty());
    assert!(registry
        .semantic_tags_for("service:unknown:does-not-exist")
        .is_empty());

    // Resource inherits semantic tags from parent service rule when not directly overridden.
    assert!(registry.has_semantic_tag(
        "resource:networking-content-delivery:elastic-load-balancing-application-load-balancer",
        "ingress"
    ));

    // Canonical CatalogServiceMetadata view.
    let meta = registry
        .service_metadata("service:databases:amazon-rds")
        .ok_or("expected service_metadata for RDS")?;
    assert_eq!(meta.slug, "amazon-rds");
    assert_eq!(meta.short_label.as_deref(), Some("RDS"));
    assert!(meta.semantic_tags.iter().any(|t| t == "database"));
    assert_eq!(
        registry.all_service_metadata().len(),
        registry.rules().services.len()
    );

    // Backward-compatible deserialization of minimal legacy rules YAML without metadata fields.
    let minimal_yaml = r#"
schema_version: 1
services:
  "service:compute:aws-lambda":
    scope: regional
    capabilities: { can_render: true }
"#;
    let parsed_minimal = CatalogRegistry::parse_curated_rules_yaml(minimal_yaml)?;
    let lambda_rule = parsed_minimal
        .services
        .get("service:compute:aws-lambda")
        .ok_or("missing minimal lambda rule")?;
    assert!(lambda_rule.semantic_tags.is_empty());
    assert_eq!(lambda_rule.short_label, None);
    assert_eq!(lambda_rule.description, None);

    Ok(())
}

#[test]
fn resolves_all_25_plus_benchmark_services_and_real_diagram_aliases() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let catalog = registry.catalog();
    assert_eq!(catalog.counts.categories, catalog.categories.len());
    assert_eq!(
        catalog.counts.services,
        catalog
            .icons
            .iter()
            .filter(|i| i.kind == p2a_schema::CatalogEntryKind::Service)
            .count()
    );
    assert_eq!(
        catalog.counts.resources,
        catalog
            .icons
            .iter()
            .filter(|i| i.kind == p2a_schema::CatalogEntryKind::Resource)
            .count()
    );
    assert_eq!(
        catalog.counts.groups,
        catalog
            .icons
            .iter()
            .filter(|i| i.kind == p2a_schema::CatalogEntryKind::Group)
            .count()
    );

    // QuickSight canonical reconciliation -> service:business-applications:amazon-quick
    for query in [
        "quicksight",
        "amazon-quicksight",
        "amazon-quick",
        "QuickSight",
        "Amazon Quick",
    ] {
        let hit = registry
            .resolve_smart(None, None, query)
            .ok_or_else(|| format!("expected QuickSight resolution for '{query}'"))?;
        assert_eq!(hit.id, "service:business-applications:amazon-quick");
        assert_eq!(hit.name, "Amazon Quick");
        assert_eq!(hit.aka.as_deref(), Some("QuickSight"));
    }

    // All 25+ new benchmark services & real diagram labels/aliases must resolve cleanly.
    let cases: &[(&str, Option<&str>, &str)] = &[
        (
            "AWS Organizations",
            Some("organizations"),
            "aws-organizations",
        ),
        ("Backup Vault", Some("backup-vault"), "aws-backup"),
        (
            "AWS Service Catalog",
            Some("service-catalog"),
            "aws-service-catalog",
        ),
        ("AWS Single Sign-On", Some("sso"), "aws-iam-identity-center"),
        (
            "AWS IAM Identity Center",
            Some("single-sign-on"),
            "aws-iam-identity-center",
        ),
        ("Amazon GuardDuty", Some("guardduty"), "amazon-guardduty"),
        ("ACM", Some("acm"), "aws-certificate-manager"),
        ("SSL Certificates", None, "aws-certificate-manager"),
        (
            "Parameter Store",
            Some("parameter-store"),
            "aws-systems-manager",
        ),
        ("Systems Manager", None, "aws-systems-manager"),
        ("Amazon SageMaker", Some("sagemaker"), "amazon-sagemaker"),
        (
            "AWS Data Migration Service",
            Some("dms"),
            "aws-database-migration-service",
        ),
        ("AWS DataSync", Some("datasync"), "aws-datasync"),
        (
            "AWS Lake Formation",
            Some("lake-formation"),
            "aws-lake-formation",
        ),
        ("Amazon AppFlow", Some("appflow"), "amazon-appflow"),
        (
            "AWS Data Exchange",
            Some("data-exchange"),
            "aws-data-exchange",
        ),
        ("SFTP", Some("sftp"), "aws-transfer-family"),
        ("AWS SFTP", None, "aws-transfer-family"),
        (
            "Kinesis Firehose",
            Some("firehose"),
            "amazon-kinesis-data-firehose",
        ),
        (
            "Amazon Kinesis Data Firehose",
            Some("aws-kinesis-data-firehose"),
            "amazon-kinesis-data-firehose",
        ),
        ("Amazon Timestream", Some("timestream"), "amazon-timestream"),
        ("AWS IoT Core", Some("iot-core"), "aws-iot-core"),
        ("AWS IoT SiteWise", Some("sitewise"), "aws-iot-sitewise"),
        ("AWS IoT TwinMaker", Some("twinmaker"), "aws-iot-twinmaker"),
        (
            "Amazon Managed Service for Grafana",
            Some("managed-grafana"),
            "amazon-managed-grafana",
        ),
        ("Amazon GameLift", Some("gamelift"), "amazon-gamelift"),
        ("AWS App Config", Some("appconfig"), "aws-appconfig"),
        ("Code Commit", Some("codecommit"), "aws-codecommit"),
        ("Code Pipeline", Some("codepipeline"), "aws-codepipeline"),
        ("AWS CloudTrail", Some("cloudtrail"), "aws-cloudtrail"),
        ("AWS CloudFormation", None, "aws-cloudformation"),
        ("Amazon EC2 Auto Scaling", None, "amazon-ec2-auto-scaling"),
        ("Lambda @Edge", Some("lambda-at-edge"), "aws-lambda"),
        (
            "CloudWatch Alarms",
            Some("cloudwatch-alarms"),
            "amazon-cloudwatch",
        ),
        (
            "CloudWatch Logs",
            Some("cloudwatch-logs"),
            "amazon-cloudwatch",
        ),
        ("AMI", Some("ami"), "amazon-ec2"),
        ("Bastion Host", Some("bastion-host"), "amazon-ec2"),
        (
            "Task Queue",
            Some("task-queue"),
            "amazon-simple-queue-service",
        ),
        ("EFS", Some("efs"), "amazon-efs"),
    ];

    for &(label, alias_slug, expected_slug) in cases {
        let by_label = registry
            .resolve_smart(None, None, label)
            .ok_or_else(|| format!("expected label '{label}' to resolve"))?;
        assert_eq!(by_label.slug, expected_slug, "label '{label}' mismatch");

        if let Some(slug) = alias_slug {
            let by_alias = registry
                .resolve_alias(slug)
                .ok_or_else(|| format!("expected alias '{slug}' to resolve"))?;
            assert_eq!(by_alias.slug, expected_slug, "alias '{slug}' mismatch");
        }
    }

    Ok(())
}

#[test]
fn non_aws_external_tools_return_none_while_aws_ses_and_chatbot_resolve() -> TestResult {
    let embedded = CatalogRegistry::from_embedded()?;

    // Also verify with a catalog containing general-icons "Email" / "Chat" entries to ensure
    // bare "Email" and "Chats" never force-match when entry_id & slug are absent/empty.
    let mut synced_catalog = embedded.catalog().clone();
    synced_catalog
        .icons
        .push(p2a_schema::catalog::CatalogIconEntry {
            id: "resource:general-icons:email".to_string(),
            kind: p2a_schema::CatalogEntryKind::Resource,
            name: "Email".to_string(),
            full_name: Some("Email".to_string()),
            slug: "email".to_string(),
            category: Some("general-icons".to_string()),
            service_entry_id: None,
            aka: None,
            asset: "icons/resources/general-icons/email.svg".to_string(),
            asset_dark: None,
        });
    synced_catalog
        .icons
        .push(p2a_schema::catalog::CatalogIconEntry {
            id: "resource:general-icons:chat".to_string(),
            kind: p2a_schema::CatalogEntryKind::Resource,
            name: "Chat".to_string(),
            full_name: Some("Chats".to_string()),
            slug: "chat".to_string(),
            category: Some("general-icons".to_string()),
            service_entry_id: None,
            aka: None,
            asset: "icons/resources/general-icons/chat.svg".to_string(),
            asset_dark: None,
        });
    let rules =
        CatalogRegistry::parse_curated_rules_yaml(p2a_catalog::EMBEDDED_CURATED_RULES_YAML)?;
    let synced = CatalogRegistry::from_parts(synced_catalog, rules, CatalogAssetMode::WithAssets)?;

    let non_aws_labels = [
        "Git",
        "GitHub",
        "GitHub Actions",
        "Github action",
        "Packer",
        "HashiCorp Packer",
        "Hashi Corp Packer",
        "Email",
        "Chats",
        "Chat",
        "Slack",
        "Jira",
        "Developer Workstation",
        "Simulated Car",
        "Simulated Electric Car",
        "Simulated Electric Car Data",
        "Third-party Data",
        "SAAS/ Partner Data",
        "Streaming Data",
        "Operational Data",
        "Others channels",
        "Other channels",
        "External Identity Provider",
        "Front-end Clients",
        "CI",
    ];

    for label in non_aws_labels {
        assert!(
            is_non_aws_external_tool(label),
            "expected '{label}' to be recognized as non-AWS external tool"
        );
        assert_eq!(
            embedded.resolve_smart_with_subtitle(None, None, label, None),
            None,
            "embedded should return None for '{label}'"
        );
        assert_eq!(
            embedded.resolve_smart_with_subtitle(Some(""), Some(""), label, Some("SES")),
            None,
            "embedded should return None for empty entry_id/slug on '{label}'"
        );
        assert_eq!(
            synced.resolve_smart_with_subtitle(None, None, label, None),
            None,
            "synced should return None for '{label}'"
        );
        assert_eq!(
            synced.resolve_smart_with_subtitle(None, Some("external"), label, None),
            None,
            "synced should return None for external slug on '{label}'"
        );
    }

    assert!(!is_non_aws_external_tool("Amazon Simple Email Service"));
    assert!(!is_non_aws_external_tool("AWS Chatbot"));
    assert!(is_non_aws_external_tool("Simulated IoT Telemetry"));
    assert!(is_non_aws_external_tool("Synthetic Sensor Feed"));
    assert!(is_non_aws_external_tool("Traffic Simulator"));
    assert!(is_non_aws_external_tool("External Webhook"));
    assert!(is_non_aws_external_tool("GitLab Runner"));
    for icon in &embedded.catalog().icons {
        if icon.kind == p2a_schema::CatalogEntryKind::Service {
            assert!(
                !is_non_aws_external_tool(&icon.name),
                "embedded AWS service '{}' must not be classified as non-AWS",
                icon.name
            );
            if let Some(full) = icon.full_name.as_deref() {
                assert!(
                    !is_non_aws_external_tool(full),
                    "embedded AWS service full_name '{full}' must not be classified as non-AWS"
                );
            }
        }
    }

    let ses = embedded
        .resolve_smart_with_subtitle(None, None, "Amazon Simple Email Service", None)
        .ok_or("Amazon Simple Email Service should resolve")?;
    assert_eq!(ses.slug, "amazon-simple-email-service");

    let chatbot = embedded
        .resolve_smart_with_subtitle(None, None, "AWS Chatbot", None)
        .ok_or("AWS Chatbot should resolve")?;
    assert_eq!(chatbot.slug, "aws-chatbot");

    let explicit_ses = synced
        .resolve_smart_with_subtitle(None, Some("ses"), "Email", None)
        .ok_or("explicit slug 'ses' should resolve")?;
    assert_eq!(explicit_ses.slug, "amazon-simple-email-service");

    Ok(())
}

#[test]
fn embedded_catalog_content_hash_matches_reproducible_sha256_digest() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let catalog = registry.catalog();
    let recomputed =
        p2a_catalog::compute_catalog_content_hash(catalog, &std::collections::BTreeMap::new())?;
    assert!(
        catalog.content_hash.starts_with("sha256:"),
        "embedded content_hash must start with 'sha256:', got '{}'",
        catalog.content_hash
    );
    assert!(
        !catalog.content_hash.contains("metadata-only"),
        "embedded content_hash must not contain placeholder 'metadata-only', got '{}'",
        catalog.content_hash
    );
    assert_eq!(catalog.content_hash, recomputed);
    Ok(())
}

#[test]
fn bedrock_curated_rule_and_external_actor_names_resolve_cleanly() -> TestResult {
    let embedded = CatalogRegistry::from_embedded()?;
    let bedrock_id = "service:artificial-intelligence:amazon-bedrock";
    match embedded.rule_for(bedrock_id) {
        p2a_catalog::ResolvedRule::Curated(rule) => {
            assert_eq!(rule.scope, p2a_schema::AwsScope::Regional);
            assert_eq!(rule.short_label.as_deref(), Some("Bedrock"));
        }
        other => return Err(format!("expected curated rule for bedrock, got {other:?}").into()),
    }

    // P1-3B: the embedded (offline, metadata-only) catalog ships Amazon Bedrock
    // directly, so aliases resolve without an icon sync.
    assert_eq!(
        embedded.resolve_alias("bedrock").map(|e| e.id.as_str()),
        Some(bedrock_id)
    );
    assert_eq!(
        embedded
            .resolve_alias("amazon-bedrock")
            .map(|e| e.id.as_str()),
        Some(bedrock_id)
    );
    let embedded_entry = embedded
        .get(bedrock_id)
        .ok_or("embedded catalog must contain amazon-bedrock")?;
    assert_eq!(
        embedded_entry.asset,
        "icons/services/artificial-intelligence/amazon-bedrock.svg"
    );

    let mut synced_catalog = embedded.catalog().clone();
    if !synced_catalog
        .icons
        .iter()
        .any(|icon| icon.id == bedrock_id)
    {
        synced_catalog
            .icons
            .push(p2a_schema::catalog::CatalogIconEntry {
                id: bedrock_id.to_string(),
                kind: p2a_schema::CatalogEntryKind::Service,
                name: "Bedrock".to_string(),
                full_name: Some("Amazon Bedrock".to_string()),
                slug: "amazon-bedrock".to_string(),
                category: Some("artificial-intelligence".to_string()),
                service_entry_id: None,
                aka: None,
                asset: "icons/services/artificial-intelligence/amazon-bedrock.svg".to_string(),
                asset_dark: None,
            });
    }
    let rules =
        CatalogRegistry::parse_curated_rules_yaml(p2a_catalog::EMBEDDED_CURATED_RULES_YAML)?;
    let synced = CatalogRegistry::from_parts(synced_catalog, rules, CatalogAssetMode::WithAssets)?;

    assert_eq!(
        synced.resolve_alias("bedrock").map(|e| e.id.as_str()),
        Some(bedrock_id)
    );
    assert_eq!(
        synced
            .resolve_alias("amazon-bedrock")
            .map(|e| e.id.as_str()),
        Some(bedrock_id)
    );

    for label in ["Test Caller", "Human Reviewer", "GitHub Repository"] {
        assert!(
            is_non_aws_external_tool(label),
            "expected '{label}' to be recognized as non-AWS external tool"
        );
        assert_eq!(
            synced.resolve_smart_with_subtitle(None, None, label, Some("Invokes Demo Lambda")),
            None,
            "external/actor label '{label}' must not fall back to subtitle match"
        );
    }

    Ok(())
}

use p2a_catalog::{CatalogRegistry, ResolvedRule};

#[test]
fn embedded_catalog_has_100_plus_entries_valid_hash_and_new_services(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let catalog = registry.catalog();
    assert!(
        catalog.icons.len() >= 100,
        "expected >= 100 embedded catalog entries, found {}",
        catalog.icons.len()
    );
    assert!(catalog.content_hash.starts_with("sha256:"));

    for slug in [
        "aws-transit-gateway",
        "aws-direct-connect",
        "aws-global-accelerator",
        "aws-privatelink",
        "amazon-vpc-lattice",
        "aws-network-firewall",
        "aws-shield",
        "aws-security-hub",
        "amazon-inspector",
        "amazon-macie",
        "aws-batch",
        "aws-app-runner",
        "amazon-emr",
        "amazon-msk",
        "amazon-fsx",
        "aws-codedeploy",
        "aws-x-ray",
        "amazon-mq",
    ] {
        let entry = registry
            .resolve_smart(None, Some(slug), slug)
            .ok_or_else(|| format!("missing catalog entry for slug '{slug}'"))?;
        assert_eq!(entry.slug, slug);
        // Uncurated services resolve cleanly via deterministic FallbackRule.
        let rule = registry.rule_for(&entry.id);
        assert!(matches!(
            rule,
            ResolvedRule::Curated(_) | ResolvedRule::Fallback(_)
        ));
    }
    Ok(())
}

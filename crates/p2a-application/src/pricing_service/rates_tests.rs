#![cfg(test)]
//! Unit tests for the unified embedded pricing SSOT table (`rates.rs` + `catalog_meta.rs`).

use super::catalog_meta::catalog_metadata;
use super::rates::{
    baseline_service_entry, baseline_unit_price_usd, lookup_aws_service_code,
    lookup_sku_unit_price_usd, region_multiplier_for, table, BillingModel,
};

#[test]
fn pricing_ssot_table_has_100_percent_baseline_sku_and_service_code_parity(
) -> Result<(), Box<dyn std::error::Error>> {
    let t = table().ok_or("embedded pricing table failed to parse")?;
    assert!(!t.services.is_empty());
    assert!(!t.skus.is_empty());

    for svc in &t.services {
        assert!(
            !svc.aws_service_code.trim().is_empty(),
            "service '{}' missing aws_service_code",
            svc.id
        );
        assert!(
            svc.min_usd.is_finite()
                && svc.est_usd.is_finite()
                && svc.max_usd.is_finite()
                && 0.0 <= svc.min_usd
                && svc.min_usd <= svc.est_usd
                && svc.est_usd <= svc.max_usd,
            "invalid price bounds for '{}'",
            svc.id
        );
        assert!(
            lookup_sku_unit_price_usd(&svc.default_sku).is_some(),
            "service '{}' default_sku '{}' missing from skus table",
            svc.id,
            svc.default_sku
        );
        assert!(
            baseline_unit_price_usd(&svc.id).is_some(),
            "service '{}' id does not resolve baseline_unit_price_usd",
            svc.id
        );
        assert_eq!(
            lookup_aws_service_code(&svc.id),
            Some(svc.aws_service_code.as_str()),
            "service '{}' id does not map back to aws_service_code",
            svc.id
        );
        for alias in &svc.exact_aliases {
            assert!(
                baseline_unit_price_usd(alias).is_some(),
                "alias '{alias}' of '{}' missing baseline price",
                svc.id
            );
            assert!(
                lookup_aws_service_code(alias).is_some(),
                "alias '{alias}' of '{}' missing aws_service_code",
                svc.id
            );
        }
    }

    for sku in &t.skus {
        assert!(
            sku.min_usd.is_finite()
                && sku.est_usd.is_finite()
                && sku.max_usd.is_finite()
                && 0.0 <= sku.min_usd
                && sku.min_usd <= sku.est_usd
                && sku.est_usd <= sku.max_usd,
            "invalid price bounds on sku {:?}",
            sku.aliases
        );
    }

    for drifting in [
        "backup",
        "dms",
        "transfer-family",
        "ses",
        "iot-core",
        "guardduty",
        "timestream",
        "datasync",
        "cloudtrail",
        "documentdb",
    ] {
        let entry = t
            .services
            .iter()
            .find(|s| s.id == drifting)
            .ok_or_else(|| format!("missing drifting service '{drifting}'"))?;
        assert!(baseline_unit_price_usd(drifting).is_some());
        assert!(lookup_sku_unit_price_usd(&entry.default_sku).is_some());
        assert!(lookup_aws_service_code(drifting).is_some());
    }

    assert_eq!(region_multiplier_for("us-east-1"), 1.0);
    assert_eq!(region_multiplier_for("ap-southeast-1"), 1.12);
    assert_eq!(region_multiplier_for("unknown-region"), 1.05);
    Ok(())
}

#[test]
fn free_services_and_v2_catalog_metadata_are_present() -> Result<(), Box<dyn std::error::Error>> {
    for slug in [
        "aws-identity-and-access-management",
        "aws-systems-manager",
        "amazon-virtual-private-cloud",
        "internet-gateway",
        "vpc-gateway-endpoint",
        "security-group",
        "aws-certificate-manager",
        "aws-cloudformation",
        "aws-organizations",
        "amazon-cloudwatch-alarm",
    ] {
        let entry = baseline_service_entry(slug)
            .ok_or_else(|| format!("missing free service entry for {slug}"))?;
        assert_eq!(entry.billing_model, BillingModel::Free, "{slug}");
        assert_eq!(entry.est_usd, 0.0, "{slug}");
    }
    let meta = catalog_metadata(None);
    assert_eq!(meta.publication_date, "2026-12-01");
    assert!(!meta.sku_hints.is_empty());
    Ok(())
}

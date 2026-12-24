use super::*;
use p2a_ports::PriceUnit;
use std::io::Cursor;

#[test]
fn cloudfront_global_csv_is_preferred_but_other_services_use_regional_first() {
    let cf = csv_offer_candidates("https://p", "AmazonCloudFront", "us-east-1");
    assert!(cf[0].ends_with("/AmazonCloudFront/current/index.csv"));
    let alb = csv_offer_candidates("https://p", "AWSELB", "us-east-1");
    assert!(alb[0].ends_with("/AWSELB/current/us-east-1/index.csv"));
}

#[test]
fn rfc4180_and_unix_line_endings() -> Result<(), Box<dyn std::error::Error>> {
    let mut rows = Vec::new();
    read_records(
        Cursor::new(b"a,b\r\n1,\"x,\"\"y\"\"\"\n2,\"multi\r\nline\"\n"),
        |r| {
            rows.push(r);
            Ok(())
        },
    )?;
    assert_eq!(rows[1].0[1], "x,\"y\"");
    assert_eq!(rows[2].0[1], "multi\r\nline");
    Ok(())
}

#[test]
fn rejects_bad_quotes() {
    for raw in [&b"a\"b,c\n"[..], &b"\"x\"z,c\n"[..], &b"\"unfinished"[..]] {
        assert!(read_records(Cursor::new(raw), |_| Ok(())).is_err());
    }
}

#[test]
fn parses_real_aws_headers_and_selects_baseline() -> Result<(), Box<dyn std::error::Error>> {
    let raw = b"\"FormatVersion\",\"v1.0\"\n\"PublicationDate\",\"2026-12-15\"\n\"Version\",\"v1\"\n\"SKU\",\"OfferCode\",\"TermType\",\"Product Family\",\"UsageType\",\"PriceDescription\",\"Unit\",\"PricePerUnit\",\"Currency\",\"Operating System\",\"Tenancy\",\"Pre Installed S/W\",\"CapacityStatus\",\"Deployment Option\",\"Instance Type\"\n\"S0\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:t3.micro\",\"t3 micro\",\"Hrs\",\"0.0104\",\"USD\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.micro\"\n\"S1\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:t3.medium\",\"t3 medium\",\"Hrs\",\"0.0416\",\"USD\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.medium\"\n\"S2\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:u-24tb1.metal\",\"metal\",\"Hrs\",\"218\",\"USD\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"u-24tb1.metal\"\n\"S3\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:t3.medium\",\"windows\",\"Hrs\",\"0.145\",\"USD\",\"Windows\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.medium\"\n\"S4\",\"AmazonEC2\",\"Reserved\",\"Compute Instance\",\"BoxUsage:t3.medium\",\"linux\",\"Hrs\",\"0.01\",\"USD\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.medium\"\n\"S5\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:t3.medium\",\"eur\",\"Hrs\",\"0.04\",\"EUR\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.medium\"\n";
    let mut rows = Vec::new();
    read_records(Cursor::new(raw), |r| {
        rows.push(r);
        Ok(())
    })?;
    let meta = parse_preamble_meta(&rows[1])
        .ok_or_else(|| std::io::Error::other("publication date metadata missing"))?;
    assert_eq!(meta.0, "publication_date");
    let cols = find_header(&rows[3]).ok_or_else(|| std::io::Error::other("CSV header missing"))?;
    let best = rows[4..]
        .iter()
        .filter_map(|r| parse_scored_rate_row("AmazonEC2", &cols, &r.0))
        .max_by_key(|x| x.0)
        .ok_or_else(|| std::io::Error::other("baseline SKU missing"))?;
    assert_eq!(best.1.sku_code.as_deref(), Some("S1"));
    assert!((best.1.unit_price_usd - 0.0416).abs() < 1e-9);
    Ok(())
}

#[test]
fn selects_s3_standard_storage_over_data_transfer_and_higher_tiers(
) -> Result<(), Box<dyn std::error::Error>> {
    let raw = b"\"SKU\",\"TermType\",\"Product Family\",\"Storage Class\",\"UsageType\",\"StartingRange\",\"PriceDescription\",\"Unit\",\"PricePerUnit\",\"Currency\"\n\"TRANSFER\",\"OnDemand\",\"Data Transfer\",\"\",\"DataTransfer-Out-Bytes\",\"0\",\"EU Stockholm transfer\",\"GB\",\"0.015\",\"USD\"\n\"HIGHER\",\"OnDemand\",\"Storage\",\"General Purpose\",\"TimedStorage-ByteHrs\",\"51200\",\"S3 Standard storage\",\"GB-Mo\",\"0.022\",\"USD\"\n\"STANDARD\",\"OnDemand\",\"Storage\",\"General Purpose\",\"TimedStorage-ByteHrs\",\"0\",\"S3 Standard storage\",\"GB-Mo\",\"0.023\",\"USD\"\n";
    let mut rows = Vec::new();
    read_records(Cursor::new(raw), |record| {
        rows.push(record);
        Ok(())
    })?;
    let cols = find_header(&rows[0]).ok_or_else(|| std::io::Error::other("CSV header missing"))?;
    let best = rows[1..]
        .iter()
        .filter_map(|record| parse_scored_rate_row("AmazonS3", &cols, &record.0))
        .max_by_key(|candidate| candidate.0)
        .ok_or_else(|| std::io::Error::other("S3 storage rate missing"))?;
    assert_eq!(best.1.unit, PriceUnit::PerGbMonth);
    assert_eq!(best.1.sku_code.as_deref(), Some("STANDARD"));
    assert!((best.1.unit_price_usd - 0.023).abs() < 1e-9);
    Ok(())
}

#[test]
fn parses_more_than_35_mib_stream_incrementally() -> Result<(), Box<dyn std::error::Error>> {
    let row = format!("{},{}\n", "x".repeat(96), "y".repeat(24));
    let mut input = Vec::with_capacity(40 * 1024 * 1024);
    input.extend_from_slice(b"a,b\n");
    for _ in 0..340_000 {
        input.extend_from_slice(row.as_bytes());
    }
    let mut count = 0;
    read_records(std::io::BufReader::new(Cursor::new(input)), |_| {
        count += 1;
        Ok(())
    })?;
    assert_eq!(count, 340_001);
    Ok(())
}

#[test]
fn selects_alb_hourly_over_trust_store_and_other_elb_skus() -> Result<(), Box<dyn std::error::Error>>
{
    let raw = b"\"SKU\",\"TermType\",\"Product Family\",\"UsageType\",\"PriceDescription\",\"Unit\",\"PricePerUnit\",\"Currency\"\n\"TRUST\",\"OnDemand\",\"Load Balancer-Application\",\"TrustStoreUsage\",\"$0.005 per associated Application load balancer Trust Store unit-hour\",\"Hrs\",\"0.005\",\"USD\"\n\"ALB_HRS\",\"OnDemand\",\"Load Balancer-Application\",\"LoadBalancerUsage\",\"$0.0225 per Application LoadBalancer-hour (or partial hour)\",\"Hrs\",\"0.0225\",\"USD\"\n\"NLB_HRS\",\"OnDemand\",\"Load Balancer-Network\",\"LoadBalancerUsage\",\"$0.0225 per Network LoadBalancer-hour (or partial hour)\",\"Hrs\",\"0.0225\",\"USD\"\n";
    let mut rows = Vec::new();
    read_records(Cursor::new(raw), |record| {
        rows.push(record);
        Ok(())
    })?;
    let cols = find_header(&rows[0]).ok_or_else(|| std::io::Error::other("CSV header missing"))?;
    let best = rows[1..]
        .iter()
        .filter_map(|record| parse_scored_rate_row("AWSELB", &cols, &record.0))
        .max_by_key(|candidate| candidate.0)
        .ok_or_else(|| std::io::Error::other("ALB rate missing"))?;
    assert_eq!(best.1.sku_code.as_deref(), Some("ALB_HRS"));
    assert_eq!(best.1.unit, PriceUnit::PerHour);
    assert!((best.1.unit_price_usd - 0.0225).abs() < 1e-9);
    Ok(())
}

#[test]
fn selects_us_cloudfront_edge_egress_over_origin_and_higher_tier(
) -> Result<(), Box<dyn std::error::Error>> {
    let raw = b"\"SKU\",\"TermType\",\"Product Family\",\"UsageType\",\"StartingRange\",\"PriceDescription\",\"Unit\",\"PricePerUnit\",\"Currency\"\n\"ZA_ORIGIN\",\"OnDemand\",\"Data Transfer\",\"ZA-DataTransfer-Out-Bytes\",\"0\",\"$0.060 per GB - All data transfer out to Origin (South Africa)\",\"GB\",\"0.060\",\"USD\"\n\"US_NEXT4PB\",\"OnDemand\",\"Data Transfer\",\"US-DataTransfer-Out-Bytes\",\"1048576\",\"$0.070 per GB - next 4 PB / month data transfer out\",\"GB\",\"0.070\",\"USD\"\n\"EU_FIRST10TB\",\"OnDemand\",\"Data Transfer\",\"EU-DataTransfer-Out-Bytes\",\"0\",\"$0.090 per GB - first 10 TB / month data transfer out\",\"GB\",\"0.090\",\"USD\"\n\"US_FIRST10TB\",\"OnDemand\",\"Data Transfer\",\"US-DataTransfer-Out-Bytes\",\"0\",\"$0.085 per GB - first 10 TB / month data transfer out\",\"GB\",\"0.085\",\"USD\"\n";
    let mut rows = Vec::new();
    read_records(Cursor::new(raw), |record| {
        rows.push(record);
        Ok(())
    })?;
    let cols = find_header(&rows[0]).ok_or_else(|| std::io::Error::other("CSV header missing"))?;
    let best = rows[1..]
        .iter()
        .filter_map(|record| parse_scored_rate_row("AmazonCloudFront", &cols, &record.0))
        .max_by_key(|candidate| candidate.0)
        .ok_or_else(|| std::io::Error::other("CloudFront rate missing"))?;
    assert_eq!(best.1.sku_code.as_deref(), Some("US_FIRST10TB"));
    assert_eq!(best.1.unit, PriceUnit::PerGb);
    assert!((best.1.unit_price_usd - 0.085).abs() < 1e-9);
    Ok(())
}

#[test]
fn selects_rds_instance_usage_over_unused_capacity_reservation(
) -> Result<(), Box<dyn std::error::Error>> {
    let raw = b"\"SKU\",\"TermType\",\"Product Family\",\"UsageType\",\"PriceDescription\",\"Unit\",\"PricePerUnit\",\"Currency\",\"Operating System\",\"Tenancy\",\"Pre Installed S/W\",\"CapacityStatus\",\"Deployment Option\",\"Database Engine\",\"Instance Type\"\n\"UNUSED_BOX\",\"OnDemand\",\"Database Instance\",\"UnusedBox:db.t4g.medium\",\"$0.070 per RDS db.t4g.medium unused capacity reservation hour\",\"Hrs\",\"0.070\",\"USD\",\"NA\",\"NA\",\"NA\",\"NA\",\"Single-AZ\",\"PostgreSQL\",\"db.t4g.medium\"\n\"INST_USAGE\",\"OnDemand\",\"Database Instance\",\"InstanceUsage:db.t4g.medium\",\"$0.065 per RDS db.t4g.medium Single-AZ PostgreSQL\",\"Hrs\",\"0.065\",\"USD\",\"NA\",\"NA\",\"NA\",\"NA\",\"Single-AZ\",\"PostgreSQL\",\"db.t4g.medium\"\n";
    let mut rows = Vec::new();
    read_records(Cursor::new(raw), |record| {
        rows.push(record);
        Ok(())
    })?;
    let cols = find_header(&rows[0]).ok_or_else(|| std::io::Error::other("CSV header missing"))?;
    let best = rows[1..]
        .iter()
        .filter_map(|record| parse_scored_rate_row("AmazonRDS", &cols, &record.0))
        .max_by_key(|candidate| candidate.0)
        .ok_or_else(|| std::io::Error::other("RDS rate missing"))?;
    assert_eq!(best.1.sku_code.as_deref(), Some("INST_USAGE"));
    assert_eq!(best.1.unit, PriceUnit::PerHour);
    assert!((best.1.unit_price_usd - 0.065).abs() < 1e-9);
    Ok(())
}

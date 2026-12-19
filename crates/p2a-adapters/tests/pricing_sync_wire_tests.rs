//! Offline loopback HTTP wire tests for `OfficialAwsBulkPricingSyncAdapter` (Wave P1)
//! and `AwsOnlinePricingAdapter` unit/multi-AZ pagination (Wave P2).

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::thread;

use p2a_adapters::cloud::pricing_sync::{
    OfficialAwsBulkPricingSyncAdapter, AWS_PRICING_SNAPSHOT_FILENAME,
};
use p2a_ports::{BulkPricingSyncRequest, NeverCancelled, PriceUnit, PricingBulkSyncPort};
use p2a_security::OutboundNetPolicy;
use serde_json::json;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn temp_snapshot_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_bulk_pricing_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

fn spawn_mock_bulk_server(
) -> Result<(SocketAddr, thread::JoinHandle<()>), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let handle = thread::spawn(move || {
        for _ in 0..16 {
            let Ok((mut sock, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");

            let body = if path == "/offers/v1.0/aws/index.csv" {
                "offerCode,publicationDate\nAmazonEC2,2026-12-15T00:00:00Z\nAmazonS3,2026-12-15T00:00:00Z\n".to_string()
            } else if path.contains("/index.csv") {
                if path.contains("AmazonEC2") {
                    "SKU,TermType,unit,pricePerUnit/USD,description,operatingSystem,tenancy\nSKU_EC2_LNX,OnDemand,Hrs,0.0416,Linux t3.medium,Linux,Shared\n".to_string()
                } else {
                    "SKU,TermType,unit,pricePerUnit/USD,description\nSKU_S3_STD,OnDemand,GB-Mo,0.023,S3 Standard\n".to_string()
                }
            } else if path == "/offers/v1.0/aws/index.json" {
                json!({
                    "formatVersion": "v1.0",
                    "disclaimer": "test",
                    "publicationDate": "2026-12-15T00:00:00Z"
                })
                .to_string()
            } else if path.contains("/AmazonEC2/current/us-east-1/index.json") {
                json!({
                    "formatVersion": "v1.0",
                    "publicationDate": "2026-12-15T00:00:00Z",
                    "version": "20261215000000",
                    "products": {
                        "SKU_EC2_LNX": {
                            "sku": "SKU_EC2_LNX",
                            "productFamily": "Compute Instance",
                            "attributes": {
                                "operatingSystem": "Linux",
                                "tenancy": "Shared",
                                "preInstalledSw": "NA",
                                "capacitystatus": "Used",
                                "deploymentOption": "Single-AZ"
                            },
                            "description": "Linux t3.medium"
                        },
                        "SKU_EC2_WIN": {
                            "sku": "SKU_EC2_WIN",
                            "productFamily": "Compute Instance",
                            "attributes": {
                                "operatingSystem": "Windows",
                                "tenancy": "Shared"
                            },
                            "description": "Windows t3.medium"
                        }
                    },
                    "terms": {
                        "OnDemand": {
                            "SKU_EC2_LNX": {
                                "SKU_EC2_LNX": {
                                    "priceDimensions": {
                                        "D1": { "unit": "Hrs", "pricePerUnit": { "USD": "0.0416000000" }, "description": "$0.0416/hr Linux t3.medium" }
                                    }
                                }
                            },
                            "SKU_EC2_WIN": {
                                "SKU_EC2_WIN": {
                                    "priceDimensions": {
                                        "D2": { "unit": "Hrs", "pricePerUnit": { "USD": "0.1450000000" }, "description": "Windows" }
                                    }
                                }
                            }
                        }
                    }
                })
                .to_string()
            } else if path.contains("/AmazonS3/current/us-east-1/index.json") {
                json!({
                    "formatVersion": "v1.0",
                    "publicationDate": "2026-12-15T00:00:00Z",
                    "version": "20261215000000",
                    "products": {
                        "SKU_S3_STD": {
                            "sku": "SKU_S3_STD",
                            "productFamily": "Storage",
                            "attributes": { "storageClass": "General Purpose" },
                            "description": "S3 Standard"
                        }
                    },
                    "terms": {
                        "OnDemand": {
                            "SKU_S3_STD": {
                                "SKU_S3_STD": {
                                    "priceDimensions": {
                                        "D_S3": { "unit": "GB-Mo", "pricePerUnit": { "USD": "0.0230000000" }, "description": "$0.023 per GB-Mo" }
                                    }
                                }
                            }
                        }
                    }
                })
                .to_string()
            } else {
                "{}".to_string()
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });
    Ok((addr, handle))
}

#[tokio::test]
async fn bulk_pricing_sync_fetches_parses_writes_verifies_and_reloads_atomically() -> TestResult {
    let (addr, handle) = spawn_mock_bulk_server()?;
    let out_dir = temp_snapshot_dir("sync_ok");
    let loopback_policy = Arc::new(RwLock::new(Some(OutboundNetPolicy::for_loopback_test(
        addr.port(),
    ))));
    let adapter = OfficialAwsBulkPricingSyncAdapter::new(Some(out_dir.clone()))
        .with_policy_override(loopback_policy);

    let req = BulkPricingSyncRequest {
        regions: vec!["us-east-1".to_string()],
        services: vec!["AmazonEC2".to_string(), "AmazonS3".to_string()],
        base_url_override: Some(format!("http://{addr}")),
    };
    let res = adapter
        .sync_official_bulk_prices(req, &NeverCancelled)
        .await
        .map_err(|e| format!("sync port error: {e}"))?;

    assert_eq!(res.publication_date, "2026-12-15T00:00:00Z");
    assert_eq!(res.service_count, 2);
    assert_eq!(res.sku_count, 2);
    assert!(res.warnings.is_empty());
    assert!(res.failed_services.is_empty());
    assert!(res.content_hash.starts_with("sha256:"));
    assert!(!res.unchanged);
    assert!(res
        .snapshot_path_redacted
        .contains(AWS_PRICING_SNAPSHOT_FILENAME));

    // Atomic snapshot file exists and passes reload SHA-256 integrity verification.
    let snap_path = out_dir.join(AWS_PRICING_SNAPSHOT_FILENAME);
    assert!(
        snap_path.is_file(),
        "expected cached snapshot file at {snap_path:?}"
    );
    let loaded = adapter
        .load_cached_snapshot()
        .map_err(|e| format!("load failed: {e}"))?
        .ok_or("expected cached snapshot")?;
    assert_eq!(loaded.content_hash, res.content_hash);
    let ec2 = loaded
        .region_rates
        .get("us-east-1")
        .and_then(|m| m.get("AmazonEC2"))
        .ok_or("missing AmazonEC2 rate")?;
    assert_eq!(ec2.unit, PriceUnit::PerHour);
    assert_eq!(ec2.sku_code.as_deref(), Some("SKU_EC2_LNX"));
    assert!((ec2.unit_price_usd - 0.0416).abs() < 1e-6);

    let s3 = loaded
        .region_rates
        .get("us-east-1")
        .and_then(|m| m.get("AmazonS3"))
        .ok_or("missing AmazonS3 rate")?;
    assert_eq!(s3.unit, PriceUnit::PerGbMonth);
    assert_eq!(s3.sku_code.as_deref(), Some("SKU_S3_STD"));
    assert!((s3.unit_price_usd - 0.023).abs() < 1e-6);

    // Tampered snapshot hash MUST be rejected on reload.
    let raw = fs::read_to_string(&snap_path)?;
    let tampered = raw.replace("0.023", "0.999");
    fs::write(&snap_path, tampered)?;
    let err = adapter
        .load_cached_snapshot()
        .err()
        .ok_or("expected tampered snapshot hash error")?;
    assert!(err.message.contains("content_hash mismatch"), "{err}");

    drop(handle);
    let _ = fs::remove_dir_all(&out_dir);
    Ok(())
}

#[tokio::test]
async fn bulk_pricing_sync_streams_over_35_mib_csv_over_network() -> TestResult {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let handle = thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut sock, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            if path == "/offers/v1.0/aws/index.json" {
                let body = json!({"publicationDate": "2026-12-20T00:00:00Z"}).to_string();
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = sock.write_all(resp.as_bytes());
            } else {
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\nConnection: close\r\n\r\nSKU,TermType,Unit,PricePerUnit/USD,OfferCode,Description,Operating System,Tenancy\r\nSKU_BIG,OnDemand,Hrs,0.0416,AmazonEC2,Linux t3.medium,Linux,Shared\r\n";
                let _ = sock.write_all(head.as_bytes());
                let chunk = "SKU_FILL,Reserved,Hrs,9.99,AmazonEC2,filler,Linux,Shared\r\n";
                let row_count = (36 * 1024 * 1024) / chunk.len() + 1;
                for _ in 0..row_count {
                    if sock.write_all(chunk.as_bytes()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let out_dir = temp_snapshot_dir("big_csv");
    let adapter = OfficialAwsBulkPricingSyncAdapter::new(Some(out_dir.clone()))
        .with_policy_override(Arc::new(RwLock::new(Some(
            OutboundNetPolicy::for_loopback_test(addr.port()),
        ))));
    let req = BulkPricingSyncRequest {
        regions: vec!["us-east-1".to_string()],
        services: vec!["AmazonEC2".to_string()],
        base_url_override: Some(format!("http://{addr}")),
    };
    let res = adapter
        .sync_official_bulk_prices(req, &NeverCancelled)
        .await
        .map_err(|e| format!("sync error: {e}"))?;
    assert!(res.failed_services.is_empty(), "{:?}", res.failed_services);
    let loaded = adapter
        .load_cached_snapshot()
        .map_err(|e| format!("load: {e}"))?
        .ok_or("snapshot missing")?;
    let rate = loaded
        .region_rates
        .get("us-east-1")
        .and_then(|m| m.get("AmazonEC2"))
        .ok_or("missing EC2")?;
    assert_eq!(rate.sku_code.as_deref(), Some("SKU_BIG"));
    let _ = fs::remove_dir_all(&out_dir);
    drop(handle);
    Ok(())
}

#[tokio::test]
async fn bulk_pricing_sync_keeps_partial_success_and_merges_verified_cache() -> TestResult {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let handle = thread::spawn(move || {
        for n in 0..7 {
            let Ok((mut sock, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let read = sock.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..read]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            let (status, ctype, body) = if path == "/offers/v1.0/aws/index.json" {
                (
                    "200 OK",
                    "application/json",
                    json!({"publicationDate": "2026-12-20T00:00:00Z"}).to_string(),
                )
            } else if path.contains("AmazonEC2") {
                let price = if n < 3 { "0.0416" } else { "0.0500" };
                ("200 OK", "text/csv", format!("SKU,TermType,Unit,PricePerUnit/USD,Description,Operating System,Tenancy\r\nSKU_EC2,OnDemand,Hrs,{price},Linux t3,Linux,Shared\r\n"))
            } else if n < 3 && path.contains("AmazonS3") {
                ("200 OK", "text/csv", "SKU,TermType,Unit,PricePerUnit/USD,Description\r\nSKU_S3,OnDemand,GB-Mo,0.023,S3\r\n".to_string())
            } else if path.contains("AmazonS3") {
                (
                    "503 Service Unavailable",
                    "text/plain",
                    "unavailable".to_string(),
                )
            } else {
                ("404 Not Found", "text/plain", "not found".to_string())
            };
            let resp = format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = sock.write_all(resp.as_bytes());
        }
    });
    let out_dir = temp_snapshot_dir("partial_merge");
    let adapter = OfficialAwsBulkPricingSyncAdapter::new(Some(out_dir.clone()))
        .with_policy_override(Arc::new(RwLock::new(Some(
            OutboundNetPolicy::for_loopback_test(addr.port()),
        ))));
    let initial_req = BulkPricingSyncRequest {
        regions: vec!["us-east-1".to_string()],
        services: vec!["AmazonEC2".to_string(), "AmazonS3".to_string()],
        base_url_override: Some(format!("http://{addr}")),
    };
    let first = adapter
        .sync_official_bulk_prices(initial_req, &NeverCancelled)
        .await
        .map_err(|e| format!("first sync: {e}"))?;
    assert!(first.failed_services.is_empty());
    let second_req = BulkPricingSyncRequest {
        regions: vec!["us-east-1".to_string()],
        services: vec!["AmazonEC2".to_string(), "AmazonS3".to_string()],
        base_url_override: Some(format!("http://{addr}")),
    };
    let second = adapter
        .sync_official_bulk_prices(second_req, &NeverCancelled)
        .await
        .map_err(|e| format!("second sync: {e}"))?;
    assert_eq!(
        second.failed_services,
        vec!["AmazonS3/us-east-1".to_string()]
    );
    assert!(!second.warnings.is_empty());
    let loaded = adapter
        .load_cached_snapshot()
        .map_err(|e| format!("load: {e}"))?
        .ok_or("snapshot missing")?;
    let region = loaded
        .region_rates
        .get("us-east-1")
        .ok_or("missing region")?;
    assert!((region.get("AmazonEC2").ok_or("EC2 missing")?.unit_price_usd - 0.05).abs() < 1e-9);
    assert!(
        (region
            .get("AmazonS3")
            .ok_or("S3 cache missing")?
            .unit_price_usd
            - 0.023)
            .abs()
            < 1e-9
    );
    let _ = fs::remove_dir_all(&out_dir);
    drop(handle);
    Ok(())
}

#[cfg(feature = "aws-live")]
#[tokio::test]
async fn online_pricing_wire_test_handles_units_pagination_and_rds_filters() -> TestResult {
    use p2a_adapters::cloud::aws_live::AwsOnlinePricingAdapter;
    use p2a_adapters::shared::aws_sigv4::AwsCredentials;
    use p2a_adapters::AwsLiveConfig;
    use p2a_ports::{CloudPricingPort, PriceQuoteRequest, SecretString};

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let handle = thread::spawn(move || {
        for _ in 0..16 {
            let Ok((mut sock, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body_start = req.find("\r\n\r\n").map(|p| p + 4).unwrap_or(0);
            let req_json: serde_json::Value =
                serde_json::from_str(&req[body_start..]).unwrap_or(json!({}));
            let service = req_json
                .get("ServiceCode")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let next_token = req_json.get("NextToken").and_then(|v| v.as_str());
            let filters = req_json
                .get("Filters")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();

            let body = match service {
                "AmazonRDS" => {
                    let has_deploy = filters.iter().any(|f| {
                        f.get("Field").and_then(|v| v.as_str()) == Some("deploymentOption")
                            && f.get("Value").and_then(|v| v.as_str()) == Some("Multi-AZ")
                    });
                    let has_pg = filters.iter().any(|f| {
                        f.get("Field").and_then(|v| v.as_str()) == Some("databaseEngine")
                            && f.get("Value").and_then(|v| v.as_str()) == Some("PostgreSQL")
                    });
                    assert!(
                        has_deploy && has_pg,
                        "expected Multi-AZ + PostgreSQL filters, got: {filters:?}"
                    );
                    json!({
                        "FormatVersion": "aws_v1",
                        "EffectiveDate": "2026-12-15",
                        "PriceList": [json!({
                            "sku": "SKU_RDS_MULTI_AZ",
                            "product": { "attributes": { "instanceType": "db.t3.medium" } },
                            "terms": { "OnDemand": { "O1": { "priceDimensions": {
                                "D1": { "unit": "Hrs", "pricePerUnit": { "USD": "0.1360000000" }, "description": "db.t3.medium Multi-AZ Postgres" }
                            } } } }
                        }).to_string()]
                    })
                }
                "AmazonS3" => {
                    if next_token.is_none() {
                        // Empty first page with NextToken -> pagination test.
                        json!({
                            "FormatVersion": "aws_v1",
                            "EffectiveDate": "2026-12-15",
                            "PriceList": [],
                            "NextToken": "token+page/2"
                        })
                    } else {
                        json!({
                            "FormatVersion": "aws_v1",
                            "EffectiveDate": "2026-12-15",
                            "PriceList": [json!({
                                "sku": "SKU_S3_P2",
                                "product": { "attributes": { "storageClass": "General Purpose" } },
                                "terms": { "OnDemand": { "O1": { "priceDimensions": {
                                    "D1": { "unit": "GB-Mo", "pricePerUnit": { "USD": "0.023" }, "description": "S3 Standard GB-Mo" }
                                } } } }
                            }).to_string()]
                        })
                    }
                }
                "AWSLambda" => json!({
                    "FormatVersion": "aws_v1",
                    "EffectiveDate": "2026-12-15",
                    "PriceList": [json!({
                        "sku": "SKU_LAMBDA_REQ",
                        "product": { "attributes": { "group": "AWSLambda-Requests" } },
                        "terms": { "OnDemand": { "O1": { "priceDimensions": {
                            "D1": { "unit": "Requests", "pricePerUnit": { "USD": "0.0000002000" }, "description": "Lambda requests" }
                        } } } }
                    }).to_string()]
                }),
                "AmazonBedrock" => json!({
                    "FormatVersion": "aws_v1",
                    "EffectiveDate": "2026-12-15",
                    "PriceList": [json!({
                        "sku": "SKU_BR_TOK",
                        "product": { "attributes": { "usagetype": "USE1-InputTokenCount" } },
                        "terms": { "OnDemand": { "O1": { "priceDimensions": {
                            "D1": { "unit": "1K tokens", "pricePerUnit": { "USD": "0.003" }, "description": "Bedrock input tokens" }
                        } } } }
                    }).to_string()]
                }),
                _ => json!({ "FormatVersion": "aws_v1", "PriceList": [] }),
            }
            .to_string();

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });

    let creds = AwsCredentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
        secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        session_token: None,
    };
    let cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_test_credentials(creds);
    let adapter = AwsOnlinePricingAdapter::new(cfg);

    // 1. RDS Multi-AZ + PostgreSQL hourly quote
    let rds = adapter
        .quote_service(
            PriceQuoteRequest {
                region: "us-east-1".to_string(),
                service_code: "AmazonRDS".to_string(),
                instance_type_hint: Some("db.t3.medium".to_string()),
                multi_az: Some(true),
                database_engine: Some("PostgreSQL".to_string()),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .map_err(|e| format!("rds quote error: {e}"))?
        .ok_or("expected RDS quote")?;
    assert_eq!(rds.unit, PriceUnit::PerHour);
    assert!((rds.unit_price_usd - 0.136).abs() < 1e-9);
    assert!((rds.monthly_usd_est - 99.28).abs() < 0.02);

    // 2. S3 pagination (page 1 empty with NextToken -> page 2 GB-Mo quote)
    let s3 = adapter
        .quote_service(
            PriceQuoteRequest {
                region: "us-east-1".to_string(),
                service_code: "AmazonS3".to_string(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .map_err(|e| format!("s3 quote error: {e}"))?
        .ok_or("expected S3 quote from page 2")?;
    assert_eq!(s3.unit, PriceUnit::PerGbMonth);
    assert_eq!(s3.sku_code.as_deref(), Some("SKU_S3_P2"));
    assert!((s3.unit_price_usd - 0.023).abs() < 1e-9);
    assert_eq!(s3.hourly_usd, 0.0);
    assert_eq!(
        s3.monthly_usd_est, 0.0,
        "GB-Mo must NEVER be multiplied by 730"
    );

    // 3. Lambda Requests -> normalized to per-million, never x730
    let lam = adapter
        .quote_service(
            PriceQuoteRequest {
                region: "us-east-1".to_string(),
                service_code: "AWSLambda".to_string(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .map_err(|e| format!("lambda quote error: {e}"))?
        .ok_or("expected Lambda quote")?;
    assert_eq!(lam.unit, PriceUnit::PerMillionRequests);
    assert!((lam.unit_price_usd - 0.20).abs() < 1e-6);
    assert_eq!(lam.hourly_usd, 0.0);
    assert_eq!(lam.monthly_usd_est, 0.0);

    // 4. Bedrock 1K tokens -> hourly_usd/monthly_usd_est stay 0.0
    let br = adapter
        .quote_service(
            PriceQuoteRequest {
                region: "us-east-1".to_string(),
                service_code: "AmazonBedrock".to_string(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .map_err(|e| format!("bedrock quote error: {e}"))?
        .ok_or("expected Bedrock quote")?;
    assert_eq!(br.unit, PriceUnit::Per1kTokens);
    assert!((br.unit_price_usd - 0.003).abs() < 1e-9);
    assert_eq!(br.hourly_usd, 0.0);
    assert_eq!(br.monthly_usd_est, 0.0);

    drop(handle);
    Ok(())
}

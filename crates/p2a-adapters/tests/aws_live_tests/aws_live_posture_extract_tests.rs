//! Offline loopback wire tests verifying AWS Live Discovery extractors populate observed posture
//! attributes truthfully onto `DiscoveredResource.attributes` (zero new AWS API calls, never
//! fabricating defaults when absent).

#![cfg(feature = "aws-live")]

use std::error::Error;

use p2a_adapters::{AwsCredentials, AwsLiveConfig, AwsLiveDiscoveryAdapter};
use p2a_ports::{CloudDiscoveryPort, DiscoveryRequest, NeverCancelled, SecretString};
use p2a_security::OutboundNetPolicy;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type TestResult = Result<(), Box<dyn Error>>;

fn test_creds() -> AwsCredentials {
    AwsCredentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
        secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        session_token: None,
    }
}

async fn read_http_target(sock: &mut TcpStream) -> String {
    let mut raw = Vec::with_capacity(2048);
    let mut buf = [0u8; 2048];
    loop {
        let n = sock.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if raw.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let header_str = String::from_utf8_lossy(&raw);
    header_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string()
}

async fn write_response(sock: &mut TcpStream, ctype: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(resp.as_bytes()).await;
}

async fn spawn_posture_mock_server() -> Result<(String, u16), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let target = read_http_target(&mut sock).await;
                let (ctype, body) = if target.starts_with("/aws/ec2") {
                    if target.contains("Action=DescribeSubnets") {
                        (
                            "text/xml",
                            "<DescribeSubnetsResponse><subnetSet><item><subnetId>subnet-1a</subnetId><vpcId>vpc-1</vpcId><availabilityZone>us-east-1a</availabilityZone><cidrBlock>10.0.1.0/24</cidrBlock><mapPublicIpOnLaunch>false</mapPublicIpOnLaunch></item></subnetSet></DescribeSubnetsResponse>".to_string(),
                        )
                    } else if target.contains("Action=DescribeInstances") {
                        (
                            "text/xml",
                            "<DescribeInstancesResponse><reservationSet><item><instancesSet><item><instanceId>i-arm1</instanceId><instanceType>t4g.medium</instanceType><placement><availabilityZone>us-east-1a</availabilityZone></placement></item></instancesSet></item></reservationSet></DescribeInstancesResponse>".to_string(),
                        )
                    } else {
                        ("text/xml", "<DescribeEmptyResponse/>".to_string())
                    }
                } else if target.starts_with("/aws/rds") {
                    (
                        "text/xml",
                        concat!(
                            "<DescribeDBInstancesResponse><DescribeDBInstancesResult><DBInstances>",
                            "<DBInstance><DBInstanceIdentifier>db-hardened</DBInstanceIdentifier><DBInstanceArn>arn:aws:rds:us-east-1:123:db:db-hardened</DBInstanceArn><MultiAZ>true</MultiAZ><StorageEncrypted>true</StorageEncrypted><BackupRetentionPeriod>14</BackupRetentionPeriod><PubliclyAccessible>false</PubliclyAccessible><KmsKeyId>arn:aws:kms:us-east-1:123:key/db</KmsKeyId><DBInstanceClass>db.t4g.medium</DBInstanceClass><Engine>postgres</Engine></DBInstance>",
                            "<DBInstance><DBInstanceIdentifier>db-insecure</DBInstanceIdentifier><MultiAZ>false</MultiAZ><StorageEncrypted>false</StorageEncrypted><BackupRetentionPeriod>0</BackupRetentionPeriod><PubliclyAccessible>true</PubliclyAccessible></DBInstance>",
                            "<DBInstance><DBInstanceIdentifier>db-minimal</DBInstanceIdentifier></DBInstance>",
                            "</DBInstances></DescribeDBInstancesResult></DescribeDBInstancesResponse>"
                        )
                        .to_string(),
                    )
                } else if target.starts_with("/aws/lambda/2015-03-31/functions") {
                    (
                        "application/json",
                        json!({
                            "Functions": [
                                {
                                    "FunctionName": "fn-with-dlq",
                                    "FunctionArn": "arn:aws:lambda:us-east-1:123:function:fn-with-dlq",
                                    "DeadLetterConfig": { "TargetArn": "arn:aws:sqs:us-east-1:123:fn-dlq" },
                                    "KMSKeyArn": "arn:aws:kms:us-east-1:123:key/lam",
                                    "Architectures": ["arm64"],
                                    "MemorySize": 512,
                                    "Timeout": 30
                                },
                                {
                                    "FunctionName": "fn-bare",
                                    "FunctionArn": "arn:aws:lambda:us-east-1:123:function:fn-bare"
                                }
                            ]
                        })
                        .to_string(),
                    )
                } else if target.starts_with("/aws/lambda/2015-03-31/event-source-mappings") {
                    (
                        "application/json",
                        json!({ "EventSourceMappings": [] }).to_string(),
                    )
                } else if target.starts_with("/aws/cloudfront/2020-05-31/distribution") {
                    (
                        "text/xml",
                        concat!(
                            "<DistributionList><IsTruncated>false</IsTruncated><Items>",
                            "<DistributionSummary><Id>E1SECURE</Id><DomainName>secure.cloudfront.net</DomainName><WebACLId>arn:aws:wafv2:us-east-1:123:global/webacl/edge/1</WebACLId><Origins><Items><Origin><OriginAccessControlId>E1OACLIVE</OriginAccessControlId></Origin></Items></Origins><DefaultCacheBehavior><ViewerProtocolPolicy>redirect-to-https</ViewerProtocolPolicy></DefaultCacheBehavior></DistributionSummary>",
                            "<DistributionSummary><Id>E2OPEN</Id><DomainName>open.cloudfront.net</DomainName><WebACLId/><DefaultCacheBehavior><ViewerProtocolPolicy>allow-all</ViewerProtocolPolicy></DefaultCacheBehavior></DistributionSummary>",
                            "</Items></DistributionList>"
                        )
                        .to_string(),
                    )
                } else if target.starts_with("/aws/efs") {
                    (
                        "application/json",
                        json!({
                            "FileSystems": [
                                { "FileSystemId": "fs-enc", "Encrypted": true, "KmsKeyId": "arn:aws:kms:us-east-1:123:key/efs" },
                                { "FileSystemId": "fs-plain", "Encrypted": false }
                            ]
                        })
                        .to_string(),
                    )
                } else if target.starts_with("/aws/elasticache") {
                    (
                        "text/xml",
                        "<DescribeCacheClustersResponse><DescribeCacheClustersResult><CacheClusters><CacheCluster><CacheClusterId>redis-1</CacheClusterId><CacheNodeType>cache.t4g.micro</CacheNodeType><AtRestEncryptionEnabled>true</AtRestEncryptionEnabled><TransitEncryptionEnabled>false</TransitEncryptionEnabled><NumCacheNodes>2</NumCacheNodes></CacheCluster></CacheClusters></DescribeCacheClustersResult></DescribeCacheClustersResponse>".to_string(),
                    )
                } else if target.starts_with("/aws/kms") {
                    (
                        "application/json",
                        json!({
                            "Keys": [
                                { "KeyId": "key-bare", "KeyArn": "arn:aws:kms:us-east-1:123:key/bare" }
                            ]
                        })
                        .to_string(),
                    )
                } else {
                    ("application/json", "{}".to_string())
                };
                write_response(&mut sock, ctype, &body).await;
            });
        }
    });
    Ok((format!("http://127.0.0.1:{port}"), port))
}

#[tokio::test]
async fn aws_live_extractors_preserve_observed_posture_without_fabricating_missing_fields(
) -> TestResult {
    let (endpoint, port) = spawn_posture_mock_server().await?;
    let cfg = AwsLiveConfig::new("us-east-1", Some("sandbox-ro".to_string()))
        .with_endpoint_override(&endpoint)
        .with_net_policy(OutboundNetPolicy::for_loopback_test(port))
        .with_test_credentials(test_creds());
    let adapter = AwsLiveDiscoveryAdapter::new(cfg);

    let graph = adapter
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                account_alias: Some("test".to_string()),
                requested_services: vec![
                    "subnet".to_string(),
                    "ec2".to_string(),
                    "rds".to_string(),
                    "lambda".to_string(),
                    "cloudfront".to_string(),
                    "efs".to_string(),
                    "elasticache".to_string(),
                    "kms".to_string(),
                ],
                max_resources: 200,
            },
            &NeverCancelled,
        )
        .await?;

    let by_id = |id: &str| {
        graph
            .resources
            .iter()
            .find(|r| r.resource_id == id)
            .ok_or_else(|| format!("missing discovered resource '{id}'"))
    };

    // Subnet & EC2
    let sub = by_id("subnet-1a")?;
    assert_eq!(
        sub.attributes.get("availability_zone"),
        Some(&json!("us-east-1a"))
    );
    assert_eq!(
        sub.attributes.get("cidr_block"),
        Some(&json!("10.0.1.0/24"))
    );

    let ec2 = by_id("i-arm1")?;
    assert_eq!(
        ec2.attributes.get("instance_type"),
        Some(&json!("t4g.medium"))
    );
    assert_eq!(
        ec2.attributes.get("availability_zone"),
        Some(&json!("us-east-1a"))
    );

    // RDS hardened vs insecure vs minimal
    let db_ok = by_id("db-hardened")?;
    assert_eq!(db_ok.attributes.get("multi_az"), Some(&json!(true)));
    assert_eq!(db_ok.attributes.get("encrypted"), Some(&json!(true)));
    assert_eq!(
        db_ok.attributes.get("backup_retention_days"),
        Some(&json!(14))
    );
    assert_eq!(
        db_ok.attributes.get("publicly_accessible"),
        Some(&json!(false))
    );
    assert_eq!(
        db_ok.attributes.get("kms_key_id"),
        Some(&json!("arn:aws:kms:us-east-1:123:key/db"))
    );
    assert_eq!(
        db_ok.attributes.get("instance_class"),
        Some(&json!("db.t4g.medium"))
    );

    let db_bad = by_id("db-insecure")?;
    assert_eq!(db_bad.attributes.get("multi_az"), Some(&json!(false)));
    assert_eq!(db_bad.attributes.get("encrypted"), Some(&json!(false)));
    assert_eq!(
        db_bad.attributes.get("backup_retention_days"),
        Some(&json!(0))
    );
    assert_eq!(
        db_bad.attributes.get("publicly_accessible"),
        Some(&json!(true))
    );

    let db_min = by_id("db-minimal")?;
    assert!(!db_min.attributes.contains_key("multi_az"));
    assert!(!db_min.attributes.contains_key("encrypted"));
    assert!(!db_min.attributes.contains_key("backup_retention_days"));
    assert!(!db_min.attributes.contains_key("publicly_accessible"));

    // Lambda with DLQ vs bare
    let lam_ok = by_id("arn:aws:lambda:us-east-1:123:function:fn-with-dlq")?;
    assert_eq!(lam_ok.attributes.get("has_dlq"), Some(&json!(true)));
    assert_eq!(
        lam_ok.attributes.get("dead_letter_target_arn"),
        Some(&json!("arn:aws:sqs:us-east-1:123:fn-dlq"))
    );
    assert_eq!(
        lam_ok.attributes.get("kms_key_id"),
        Some(&json!("arn:aws:kms:us-east-1:123:key/lam"))
    );
    assert_eq!(lam_ok.attributes.get("architecture"), Some(&json!("arm64")));

    let lam_bare = by_id("arn:aws:lambda:us-east-1:123:function:fn-bare")?;
    assert!(!lam_bare.attributes.contains_key("has_dlq"));
    assert!(!lam_bare.attributes.contains_key("dead_letter_target_arn"));
    assert!(!lam_bare.attributes.contains_key("kms_key_id"));

    // CloudFront secure vs open
    let cf_ok = by_id("cf:E1SECURE")?;
    assert_eq!(
        cf_ok.attributes.get("waf_web_acl_id"),
        Some(&json!("arn:aws:wafv2:us-east-1:123:global/webacl/edge/1"))
    );
    assert_eq!(
        cf_ok.attributes.get("origin_access_control"),
        Some(&json!("E1OACLIVE"))
    );
    assert_eq!(cf_ok.attributes.get("oac_enabled"), Some(&json!(true)));
    assert_eq!(cf_ok.attributes.get("https_only"), Some(&json!(true)));

    let cf_open = by_id("cf:E2OPEN")?;
    assert!(!cf_open.attributes.contains_key("waf_web_acl_id"));
    assert!(!cf_open.attributes.contains_key("oac_enabled"));
    assert_eq!(cf_open.attributes.get("https_only"), Some(&json!(false)));

    // EFS & ElastiCache & KMS bare
    assert_eq!(
        by_id("efs:fs-enc")?.attributes.get("encrypted"),
        Some(&json!(true))
    );
    assert_eq!(
        by_id("efs:fs-plain")?.attributes.get("encrypted"),
        Some(&json!(false))
    );

    let redis = by_id("elasticache:redis-1")?;
    assert_eq!(redis.attributes.get("encrypted"), Some(&json!(true)));
    assert_eq!(redis.attributes.get("tls_enabled"), Some(&json!(false)));
    assert_eq!(
        redis.attributes.get("instance_type"),
        Some(&json!("cache.t4g.micro"))
    );

    let kms_bare = by_id("arn:aws:kms:us-east-1:123:key/bare")?;
    assert!(!kms_bare.attributes.contains_key("key_rotation_enabled"));
    Ok(())
}

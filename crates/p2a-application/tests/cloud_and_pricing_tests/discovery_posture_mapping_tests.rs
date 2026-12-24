//! End-to-end verification that `map_discovered_graph_to_document` forwards normalized, redacted
//! posture attributes onto `Node.metadata` / `Container.metadata` and feeds `p2a-well-architected`.

use std::collections::BTreeMap;
use std::error::Error;

use p2a_application::map_discovered_graph_to_document;
use p2a_catalog::CatalogRegistry;
use p2a_ports::{CloudTargetKind, DiscoveredGraph, DiscoveredResource, CLOUD_RESOURCE_KIND_ATTR};
use p2a_well_architected::{FindingStatus, ReviewOptions, RuleRegistry};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn Error>>;

fn attrs(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

#[test]
fn discovery_mapper_forwards_normalized_posture_redacts_secrets_and_feeds_wa_rules() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let graph = DiscoveredGraph {
        scan_id: "scan-posture-g1".to_string(),
        target_kind: CloudTargetKind::AwsLive,
        region: "us-east-1".to_string(),
        account_alias: Some("prod".to_string()),
        scanned_at_epoch_secs: 1_700_000_000,
        resources: vec![
            DiscoveredResource {
                resource_id: "vpc-1".to_string(),
                arn: None,
                resource_kind: "vpc".to_string(),
                catalog_entry_id: None,
                name: "Prod VPC".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: Some("vpc-1".to_string()),
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: attrs(&[("cidr_block", json!("10.0.0.0/16"))]),
            },
            DiscoveredResource {
                resource_id: "subnet-priv-a".to_string(),
                arn: None,
                resource_kind: "subnet".to_string(),
                catalog_entry_id: None,
                name: "Private A".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: Some("vpc-1".to_string()),
                subnet_id: Some("subnet-priv-a".to_string()),
                is_public_subnet: Some(false),
                tags: BTreeMap::new(),
                attributes: attrs(&[("availability_zone", json!("us-east-1a"))]),
            },
            DiscoveredResource {
                resource_id: "db-hardened".to_string(),
                arn: Some("arn:aws:rds:us-east-1:123:db:db-hardened".to_string()),
                resource_kind: "rds".to_string(),
                catalog_entry_id: None,
                name: "Hardened DB".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: Some("vpc-1".to_string()),
                subnet_id: Some("subnet-priv-a".to_string()),
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: attrs(&[
                    ("multi_az", json!("true")),
                    ("encrypted", json!("true")),
                    ("backup_retention_days", json!("14")),
                    ("publicly_accessible", json!("false")),
                    ("db_password", json!("SuperSecret123")),
                    ("notes", json!("key=AKIAIOSFODNN7EXAMPLE")),
                ]),
            }
            .with_cloud_resource_kind("rds", "db_instance"),
            DiscoveredResource {
                resource_id: "db-insecure".to_string(),
                arn: Some("arn:aws:rds:us-east-1:123:db:db-insecure".to_string()),
                resource_kind: "rds".to_string(),
                catalog_entry_id: None,
                name: "Insecure DB".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: Some("vpc-1".to_string()),
                subnet_id: Some("subnet-priv-a".to_string()),
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: attrs(&[
                    ("multi_az", json!(false)),
                    ("encrypted", json!(false)),
                    ("backup_retention_days", json!(0)),
                    ("publicly_accessible", json!(true)),
                ]),
            }
            .with_cloud_resource_kind("rds", "db_instance"),
        ],
        relations: Vec::new(),
        partial_failures: Vec::new(),
        truncated_at_limit: false,
    };

    let (doc, unknown) = map_discovered_graph_to_document(&graph, &registry, "disc-g1");
    assert!(unknown.is_empty());

    let topo = &doc.pages[0].topology;
    let subnet = topo
        .containers
        .iter()
        .find(|c| c.label == "Private A")
        .ok_or("missing subnet container")?;
    assert_eq!(
        subnet.metadata.get("availability_zone"),
        Some(&json!("us-east-1a"))
    );

    let hardened = topo
        .nodes
        .iter()
        .find(|n| n.label == "Hardened DB")
        .ok_or("missing hardened DB")?;
    assert_eq!(hardened.metadata.get("multi_az"), Some(&json!(true)));
    assert_eq!(hardened.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(
        hardened.metadata.get("backup_retention_days"),
        Some(&json!(14))
    );
    assert_eq!(
        hardened.metadata.get("publicly_accessible"),
        Some(&json!(false))
    );
    assert!(!hardened.metadata.contains_key(CLOUD_RESOURCE_KIND_ATTR));
    assert!(!hardened.metadata.contains_key("db_password"));
    let dumped = serde_json::to_string(&hardened.metadata)?;
    assert!(!dumped.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!dumped.contains("SuperSecret123"));

    let insecure = topo
        .nodes
        .iter()
        .find(|n| n.label == "Insecure DB")
        .ok_or("missing insecure DB")?;

    let report = RuleRegistry::default_aws_rules().evaluate_with_catalog(
        &doc,
        &ReviewOptions::default(),
        &registry,
    )?;

    for rule_id in [
        "REL-MULTI-AZ-MISSING-001",
        "SEC-ENCRYPTION-MISSING-001",
        "REL-BACKUP-MISSING-001",
        "SEC-PUBLIC-DATABASE-001",
    ] {
        assert!(
            !report
                .findings
                .iter()
                .any(|f| f.rule_id == rule_id && f.affected_ids.contains(&hardened.id)),
            "hardened DB must not trigger {rule_id}, findings={:?}",
            report.findings
        );
        assert!(
            report.findings.iter().any(|f| {
                f.rule_id == rule_id
                    && f.status == FindingStatus::Open
                    && f.affected_ids.contains(&insecure.id)
            }),
            "insecure DB must trigger confirmed Open finding for {rule_id}"
        );
    }
    Ok(())
}

//! Extraction helpers for AWS database and search discovery actions
//! (RDS, Aurora/Neptune DB Clusters, ElastiCache, DynamoDB, OpenSearch).

use std::collections::BTreeMap;

use p2a_ports::DiscoveredResource;
use serde_json::{json, Value};

use super::accumulator::{
    array_at, bool_field, insert_bool_attr, insert_str_attr, insert_u64_attr, str_field, u64_field,
    values_at, ExtractionAccumulator,
};

pub(super) fn extract_rds_instances(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for db in array_at(
        val,
        &[
            &["DBInstances"],
            &[
                "DescribeDBInstancesResponse",
                "DescribeDBInstancesResult",
                "DBInstances",
                "DBInstance",
            ],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(id) = str_field(db, &["DBInstanceIdentifier"]) else {
            continue;
        };
        let vpc_id = str_field(db, &["VpcId"])
            .or_else(|| {
                db.get("DBSubnetGroup")
                    .and_then(|g| str_field(g, &["VpcId"]))
            })
            .map(str::to_string);
        let subnet_id = str_field(db, &["SubnetId"])
            .or_else(|| {
                db.get("DBSubnetGroup")
                    .and_then(|g| {
                        array_at(
                            g,
                            &[&["Subnets", "Subnet"], &["Subnets", "member"], &["Subnets"]],
                        )
                    })
                    .and_then(|arr| arr.first())
                    .and_then(|s| str_field(s, &["SubnetIdentifier", "SubnetId"]))
            })
            .map(str::to_string);
        let mut attributes = BTreeMap::new();
        insert_bool_attr(&mut attributes, "multi_az", bool_field(db, &["MultiAZ"]));
        if let Some(enc) = bool_field(db, &["StorageEncrypted"]) {
            attributes.insert("encrypted".to_string(), json!(enc));
            attributes.insert("storage_encrypted".to_string(), json!(enc));
        }
        if let Some(days) = u64_field(db, &["BackupRetentionPeriod"]) {
            attributes.insert("backup_retention_days".to_string(), json!(days));
            attributes.insert("backup_retention_period".to_string(), json!(days));
        }
        insert_bool_attr(
            &mut attributes,
            "publicly_accessible",
            bool_field(db, &["PubliclyAccessible"]),
        );
        insert_str_attr(&mut attributes, "kms_key_id", str_field(db, &["KmsKeyId"]));
        insert_str_attr(
            &mut attributes,
            "instance_class",
            str_field(db, &["DBInstanceClass"]),
        );
        insert_str_attr(&mut attributes, "engine", str_field(db, &["Engine"]));
        acc.push_resource(
            DiscoveredResource {
                resource_id: id.to_string(),
                arn: str_field(db, &["DBInstanceArn"]).map(str::to_string),
                resource_kind: "rds".to_string(),
                catalog_entry_id: None,
                name: id.to_string(),
                region: acc.region.to_string(),
                vpc_id,
                subnet_id,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes,
            }
            .with_cloud_resource_kind("rds", "db_instance"),
        );
    }
}

pub(super) fn extract_db_clusters(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = values_at(
        val,
        &[
            &["DBClusters", "DBCluster"],
            &["DBClusters"],
            &[
                "DescribeDBClustersResponse",
                "DescribeDBClustersResult",
                "DBClusters",
                "DBCluster",
            ],
            &[
                "DescribeDBClustersResponse",
                "DescribeDBClustersResult",
                "DBClusters",
            ],
        ],
    );
    for cluster in items {
        let Some(id) = str_field(cluster, &["DBClusterIdentifier"]) else {
            continue;
        };
        let engine = str_field(cluster, &["Engine"]).unwrap_or("");
        let engine_lower = engine.to_ascii_lowercase();
        let is_neptune = engine_lower.contains("neptune");
        let is_aurora = engine_lower.contains("aurora") || engine.is_empty();
        if !is_neptune && !is_aurora {
            continue;
        }
        let arn = str_field(cluster, &["DBClusterArn"]).map(str::to_string);
        let mut attrs = BTreeMap::new();
        insert_str_attr(&mut attrs, "engine", (!engine.is_empty()).then_some(engine));
        insert_bool_attr(
            &mut attrs,
            "storage_encrypted",
            bool_field(cluster, &["StorageEncrypted"]),
        );
        insert_bool_attr(
            &mut attrs,
            "encrypted",
            bool_field(cluster, &["StorageEncrypted"]),
        );
        insert_u64_attr(
            &mut attrs,
            "backup_retention_days",
            u64_field(cluster, &["BackupRetentionPeriod"]),
        );
        insert_str_attr(&mut attrs, "kms_key_id", str_field(cluster, &["KmsKeyId"]));
        let res_id = arn.clone().unwrap_or_else(|| id.to_string());
        let (kind_a, kind_b) = if is_neptune {
            ("neptune", "cluster")
        } else {
            ("aurora", "cluster")
        };
        acc.push_ext(res_id, arn, (kind_a, kind_a, kind_b), id.to_string(), attrs);
    }
}

pub(super) fn extract_elasticache_clusters(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = values_at(
        val,
        &[
            &["CacheClusters"],
            &[
                "DescribeCacheClustersResponse",
                "DescribeCacheClustersResult",
                "CacheClusters",
                "CacheCluster",
            ],
        ],
    );
    for cluster in items {
        let Some(id) = str_field(cluster, &["CacheClusterId"]) else {
            continue;
        };
        let arn = str_field(cluster, &["ARN"]).map(str::to_string);
        let mut attrs = BTreeMap::new();
        insert_str_attr(
            &mut attrs,
            "instance_type",
            str_field(cluster, &["CacheNodeType"]),
        );
        insert_bool_attr(
            &mut attrs,
            "encrypted",
            bool_field(cluster, &["AtRestEncryptionEnabled"]),
        );
        insert_bool_attr(
            &mut attrs,
            "tls_enabled",
            bool_field(cluster, &["TransitEncryptionEnabled"]),
        );
        insert_u64_attr(
            &mut attrs,
            "node_count",
            u64_field(cluster, &["NumCacheNodes"]),
        );
        let res_id = arn.clone().unwrap_or_else(|| format!("elasticache:{id}"));
        acc.push_ext(
            res_id,
            arn,
            ("elasticache", "elasticache", "cluster"),
            id.to_string(),
            attrs,
        );
    }
}

pub(super) fn extract_dynamodb_tables(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for t in val
        .get("TableNames")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(name) = t.as_str().filter(|s| !s.is_empty()) {
            acc.push_ext(
                format!("ddb:{name}"),
                None,
                ("dynamodb", "dynamodb", "table"),
                name.to_string(),
                BTreeMap::new(),
            );
        }
    }
    let table_objs: Vec<&Value> = val
        .get("Tables")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_else(|| val.get("Table").into_iter().collect());
    for tbl in table_objs {
        let Some(name) = str_field(tbl, &["TableName"]) else {
            continue;
        };
        let mut attributes = BTreeMap::new();
        if let Some(sse) = tbl.get("SSEDescription") {
            match str_field(sse, &["Status"]) {
                Some(s) if s.eq_ignore_ascii_case("ENABLED") => {
                    attributes.insert("encrypted".to_string(), json!(true));
                }
                Some(s) if s.eq_ignore_ascii_case("DISABLED") => {
                    attributes.insert("encrypted".to_string(), json!(false));
                }
                _ => {}
            }
            insert_str_attr(
                &mut attributes,
                "kms_key_id",
                str_field(sse, &["KMSMasterKeyArn"]),
            );
        }
        if let Some(pitr_status) = tbl
            .get("PointInTimeRecoveryDescription")
            .and_then(|p| str_field(p, &["PointInTimeRecoveryStatus"]))
        {
            if pitr_status.eq_ignore_ascii_case("ENABLED") {
                attributes.insert("pitr_enabled".to_string(), json!(true));
            } else if pitr_status.eq_ignore_ascii_case("DISABLED") {
                attributes.insert("pitr_enabled".to_string(), json!(false));
            }
        }
        acc.push_ext(
            format!("ddb:{name}"),
            str_field(tbl, &["TableArn"]).map(str::to_string),
            ("dynamodb", "dynamodb", "table"),
            name.to_string(),
            attributes,
        );
    }
}

pub(super) fn extract_opensearch_domains(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for dom in array_at(val, &[&["DomainNames"]]).into_iter().flatten() {
        if let Some(name) = str_field(dom, &["DomainName"]) {
            acc.push_ext(
                format!("opensearch:{name}"),
                None,
                ("opensearch", "opensearch", "domain"),
                name.to_string(),
                BTreeMap::new(),
            );
        }
    }
}

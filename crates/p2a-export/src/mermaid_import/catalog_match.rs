//! Smart AWS catalog service matching for Mermaid node labels.

use p2a_catalog::CatalogRegistry;
use p2a_schema::model::{CatalogEntryKind, CatalogRef};

pub(crate) fn keyword_catalog_match<'a>(
    label: &str,
    registry: &'a CatalogRegistry,
) -> Option<&'a p2a_schema::catalog::CatalogIconEntry> {
    let l = label.to_ascii_lowercase();
    let pairs: &[(&[&str], &str)] = &[
        (&["cloudfront", "cdn"], "amazon-cloudfront"),
        (&["waf"], "aws-waf"),
        (&["route 53", "route53", "r53", "dns"], "amazon-route-53"),
        (
            &["api gateway", "apigw", "api-gateway"],
            "amazon-api-gateway",
        ),
        (
            &[
                "alb",
                "application load balancer",
                "load balancer",
                "elb",
                "nlb",
            ],
            "elastic-load-balancing",
        ),
        (&["lambda"], "aws-lambda"),
        (&["fargate"], "aws-fargate"),
        (
            &["ecs", "container service"],
            "amazon-elastic-container-service",
        ),
        (&["eks", "kubernetes"], "amazon-eks"),
        (&["ec2", "instance"], "amazon-ec2"),
        (&["aurora"], "amazon-aurora"),
        (&["rds", "postgres", "mysql", "database"], "amazon-rds"),
        (&["dynamodb", "dynamo"], "amazon-dynamodb"),
        (
            &["s3", "simple storage", "bucket"],
            "amazon-simple-storage-service",
        ),
        (&["sqs", "queue"], "amazon-simple-queue-service"),
        (
            &["sns", "notification", "topic"],
            "amazon-simple-notification-service",
        ),
        (&["elasticache", "redis", "memcached"], "amazon-elasticache"),
        (&["eventbridge", "event bus"], "amazon-eventbridge"),
        (
            &["step functions", "sfn", "state machine"],
            "aws-step-functions",
        ),
        (&["cognito", "auth"], "amazon-cognito"),
        (&["cloudwatch", "logs", "monitoring"], "amazon-cloudwatch"),
        (&["kms", "key"], "aws-key-management-service"),
        (&["secrets manager", "secret"], "aws-secrets-manager"),
        (&["ssm", "parameter store"], "aws-systems-manager"),
        (&["iam", "role"], "aws-identity-and-access-management"),
        (&["bedrock"], "amazon-bedrock"),
        (&["kinesis"], "amazon-kinesis"),
        (
            &["users", "user", "client", "customer", "browser", "actor"],
            "users",
        ),
    ];
    for (needles, slug_hint) in pairs {
        if needles.iter().any(|n| l.contains(n)) {
            if let Some(entry) = registry.find_icon_by_slug_contains(slug_hint) {
                return Some(entry);
            }
        }
    }
    if l.contains("aws") || l.contains("amazon") {
        return registry
            .search(label, 5)
            .into_iter()
            .find(|e| e.kind == CatalogEntryKind::Service);
    }
    None
}

pub(crate) fn catalog_ref_from_entry(entry: &p2a_schema::catalog::CatalogIconEntry) -> CatalogRef {
    CatalogRef {
        catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
        entry_id: entry.id.clone(),
        kind: entry.kind,
        category: entry.category.clone(),
        slug: entry.slug.clone(),
        asset: Some(entry.asset.clone()),
        service_entry_id: entry.service_entry_id.clone(),
        aliases: entry.aka.iter().cloned().collect(),
        catalog_content_hash: None,
    }
}

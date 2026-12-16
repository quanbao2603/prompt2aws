//! Distinct, honest `CapabilityMatrix` tables for AWS Live vs MiniStack (`AGENTS.md` §8, `P1-7`).
//!
//! MiniStack reports `can_discover = true` ONLY for services actually enumerated by
//! `MiniStackDiscoveryAdapter::discover`, and `can_deploy = false`, `can_destroy = false`,
//! `can_read_logs = false`, `can_price = false` across all services.

use std::collections::BTreeMap;

use p2a_schema::catalog::CapabilityMatrix;

/// Honest capability matrix for live AWS read-only discovery & logs.
pub fn aws_live_capabilities() -> BTreeMap<String, CapabilityMatrix> {
    let mut map = BTreeMap::new();
    let full_ro = |can_read_logs: bool, can_price: bool, supports_local: bool| CapabilityMatrix {
        can_discover: true,
        can_render: true,
        can_deploy: false,
        can_destroy: false,
        can_read_logs,
        can_price,
        supports_local,
        requires_approval: true,
    };

    for (svc, logs, price, local) in [
        ("vpc", false, false, true),
        ("subnet", false, false, true),
        ("ec2", true, true, true),
        ("nat_gateway", false, true, false),
        ("igw", false, false, false),
        ("alb", false, true, false),
        ("rds", true, true, false),
        ("lambda", true, true, true),
        ("s3", false, true, true),
        ("dynamodb", false, true, true),
        ("sqs", false, true, true),
        ("sns", false, true, true),
        ("ecs", true, true, false),
        ("cloudfront", false, true, false),
        ("apigateway", true, true, false),
        ("cognito", false, true, false),
        ("eventbridge", false, true, false),
        ("stepfunctions", true, true, false),
        ("appsync", true, true, false),
        ("eks", true, true, false),
        ("elasticache", false, true, false),
        ("route53", false, true, false),
        ("waf", false, true, false),
        ("kms", false, true, false),
        ("secretsmanager", false, true, false),
        ("efs", false, true, false),
        ("ecr", false, true, false),
        ("opensearch", false, true, false),
    ] {
        map.insert(svc.to_string(), full_ro(logs, price, local));
    }

    // No dedicated DiscoveryAction/extractor implemented yet; report can_discover=false honestly.
    let render_and_price_only = CapabilityMatrix {
        can_discover: false,
        can_render: true,
        can_deploy: false,
        can_destroy: false,
        can_read_logs: false,
        can_price: true,
        supports_local: false,
        requires_approval: true,
    };
    for svc in ["aurora", "neptune", "fargate"] {
        map.insert(svc.to_string(), render_and_price_only.clone());
    }
    map
}

/// Truthful capability matrix for offline `Mock` discovery target (`MockCloudDiscoveryAdapter`).
///
/// Reflects strictly the sample resources synthesized offline (`vpc`, `subnet`, `ec2`, `s3`,
/// `lambda`, `rds`) without claiming live AWS discovery breadth or pricing/deployment support.
pub fn mock_capabilities() -> BTreeMap<String, CapabilityMatrix> {
    let mut map = BTreeMap::new();
    let mock_entry = CapabilityMatrix {
        can_discover: true,
        can_render: true,
        can_deploy: false,
        can_destroy: false,
        can_read_logs: false,
        can_price: false,
        supports_local: true,
        requires_approval: true,
    };
    for svc in ["vpc", "subnet", "ec2", "s3", "lambda", "rds"] {
        map.insert(svc.to_string(), mock_entry.clone());
    }
    map
}

/// Truthful capability matrix for local MiniStack / LocalStack emulation (`AGENTS.md` §8, `P1-7`).
///
/// `can_discover` is `true` ONLY for the emulated services enumerated by `MiniStackDiscoveryAdapter`
/// (`vpc`, `subnet`, `s3`, `dynamodb`, `sqs`, `lambda`, `ecs`; `ec2` compute instances are not
/// enumerated by `MiniStackAction::ALL`), while `can_deploy`, `can_destroy`, `can_read_logs`, and
/// `can_price` remain strictly `false`.
pub fn ministack_capabilities() -> BTreeMap<String, CapabilityMatrix> {
    let mut map = BTreeMap::new();
    let local_discoverable = CapabilityMatrix {
        can_discover: true,
        can_render: true,
        can_deploy: false,
        can_destroy: false,
        can_read_logs: false,
        can_price: false,
        supports_local: true,
        requires_approval: true,
    };
    let local_render_only = CapabilityMatrix {
        can_discover: false,
        can_render: true,
        can_deploy: false,
        can_destroy: false,
        can_read_logs: false,
        can_price: false,
        supports_local: true,
        requires_approval: true,
    };
    let unsupported = CapabilityMatrix {
        can_discover: false,
        can_render: true,
        can_deploy: false,
        can_destroy: false,
        can_read_logs: false,
        can_price: false,
        supports_local: false,
        requires_approval: true,
    };

    for svc in ["vpc", "subnet", "s3", "dynamodb", "sqs", "lambda", "ecs"] {
        map.insert(svc.to_string(), local_discoverable.clone());
    }
    for svc in ["ec2", "sns"] {
        map.insert(svc.to_string(), local_render_only.clone());
    }
    for svc in ["cloudfront", "aurora", "neptune", "fargate", "alb", "rds"] {
        map.insert(svc.to_string(), unsupported.clone());
    }
    map
}

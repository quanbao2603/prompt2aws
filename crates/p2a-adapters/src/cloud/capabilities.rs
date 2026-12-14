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
    let full_ro = |can_read_logs: bool, supports_local: bool| CapabilityMatrix {
        can_discover: true,
        can_render: true,
        can_deploy: false,
        can_destroy: false,
        can_read_logs,
        can_price: true,
        supports_local,
        requires_approval: true,
    };

    for (svc, logs, local) in [
        ("vpc", false, true),
        ("subnet", false, true),
        ("ec2", true, true),
        ("alb", false, false),
        ("rds", true, false),
        ("aurora", true, false),
        ("neptune", true, false),
        ("lambda", true, true),
        ("s3", false, true),
        ("dynamodb", false, true),
        ("sqs", false, true),
        ("sns", false, true),
        ("ecs", true, false),
        ("fargate", true, false),
        ("cloudfront", false, false),
        ("apigateway", true, false),
        ("cognito", false, false),
        ("eventbridge", false, false),
        ("stepfunctions", true, false),
        ("appsync", true, false),
        ("eks", true, false),
        ("elasticache", false, false),
        ("route53", false, false),
        ("wafv2", false, false),
        ("kms", false, false),
        ("secretsmanager", false, false),
        ("efs", false, false),
        ("ecr", false, false),
        ("opensearch", false, false),
    ] {
        map.insert(svc.to_string(), full_ro(logs, local));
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

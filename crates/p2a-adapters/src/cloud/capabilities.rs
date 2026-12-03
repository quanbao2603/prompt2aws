//! Distinct, honest `CapabilityMatrix` tables for AWS Live vs MiniStack (`AGENTS.md` §8).
//!
//! MiniStack NEVER claims full parity with live AWS: services like CloudFront, Aurora,
//! Neptune, and Cost & Usage Report explicitly have `can_discover = false`.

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
    ] {
        map.insert(svc.to_string(), full_ro(logs, local));
    }
    map
}

/// Narrowed honest capability matrix for local MiniStack emulation (`AGENTS.md` §8).
pub fn ministack_capabilities() -> BTreeMap<String, CapabilityMatrix> {
    let mut map = BTreeMap::new();
    let supported = |can_read_logs: bool| CapabilityMatrix {
        can_discover: true,
        can_render: true,
        can_deploy: false,
        can_destroy: false,
        can_read_logs,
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

    for (svc, logs) in [
        ("vpc", false),
        ("subnet", false),
        ("ec2", false),
        ("lambda", true),
        ("s3", false),
        ("dynamodb", false),
        ("sqs", false),
        ("sns", false),
    ] {
        map.insert(svc.to_string(), supported(logs));
    }
    for svc in [
        "cloudfront",
        "aurora",
        "neptune",
        "ecs",
        "fargate",
        "alb",
        "rds",
    ] {
        map.insert(svc.to_string(), unsupported.clone());
    }
    map
}

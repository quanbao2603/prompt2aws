//! Distinct, honest `CapabilityMatrix` tables for AWS Live vs MiniStack (`AGENTS.md` §8, `P1-7`).
//!
//! MiniStack NEVER claims capabilities it does not implement: until live MiniStack resource
//! discovery & log endpoints are wired, ALL services honestly report `can_discover = false`
//! and `can_read_logs = false` while accurately reflecting local diagram rendering support.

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

/// Truthful capability matrix for local MiniStack emulation (`AGENTS.md` §8, `P1-7`).
///
/// Live MiniStack resource enumeration & log query endpoints are not yet implemented
/// (`MiniStackDiscoveryAdapter` currently provides health-check verification only),
/// so `can_discover` and `can_read_logs` are strictly `false` for all services.
pub fn ministack_capabilities() -> BTreeMap<String, CapabilityMatrix> {
    let mut map = BTreeMap::new();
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

    for svc in [
        "vpc", "subnet", "ec2", "lambda", "s3", "dynamodb", "sqs", "sns",
    ] {
        map.insert(svc.to_string(), local_render_only.clone());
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

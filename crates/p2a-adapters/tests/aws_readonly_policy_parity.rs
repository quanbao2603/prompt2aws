#![cfg(feature = "aws-live")]

use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::path::Path;

use p2a_adapters::cloud::aws_live::DISCOVERY_IAM_ACTIONS;
use serde_json::Value;

#[test]
fn aws_readonly_policy_json_matches_discovery_iam_actions_100_percent() -> Result<(), Box<dyn Error>>
{
    let policy_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("aws-readonly-policy.json");
    let raw = fs::read_to_string(&policy_path)?;
    let doc: Value = serde_json::from_str(&raw)?;

    let statements = doc
        .get("Statement")
        .and_then(Value::as_array)
        .ok_or("policy Statement must be an array")?;

    let mut discovery_actions = BTreeSet::new();
    let mut preflight_actions = BTreeSet::new();
    for stmt in statements {
        let sid = stmt.get("Sid").and_then(Value::as_str).unwrap_or_default();
        assert_eq!(stmt.get("Effect").and_then(Value::as_str), Some("Allow"));
        assert_eq!(stmt.get("Resource").and_then(Value::as_str), Some("*"));
        let actions = stmt
            .get("Action")
            .and_then(Value::as_array)
            .ok_or("Statement.Action must be an array")?;
        for act in actions {
            let s = act.as_str().ok_or("Action entry must be a string")?.trim();
            assert!(
                !s.contains('*'),
                "read-only policy must not use wildcard action '{s}'"
            );
            let op = s.split(':').nth(1).unwrap_or_default();
            assert!(
                op.starts_with("Describe")
                    || op.starts_with("List")
                    || op.starts_with("Get")
                    || op == "GET"
                    || op == "FilterLogEvents",
                "unexpected non-readonly action '{s}'"
            );
            if sid == "Prompt2AwsOptionalPreflightIdentity" {
                assert!(
                    preflight_actions.insert(s.to_string()),
                    "duplicate optional preflight action '{s}' in examples/aws-readonly-policy.json"
                );
            } else {
                assert!(
                    discovery_actions.insert(s.to_string()),
                    "duplicate IAM action '{s}' in examples/aws-readonly-policy.json"
                );
            }
        }
    }

    let mut code_actions = BTreeSet::new();
    for &act in DISCOVERY_IAM_ACTIONS {
        assert!(
            code_actions.insert(act.to_string()),
            "duplicate IAM action '{act}' in DISCOVERY_IAM_ACTIONS"
        );
    }

    assert_eq!(
        discovery_actions, code_actions,
        "examples/aws-readonly-policy.json drifted from DISCOVERY_IAM_ACTIONS"
    );
    assert_eq!(DISCOVERY_IAM_ACTIONS.len(), 35);

    if !preflight_actions.is_empty() {
        let expected_preflight: BTreeSet<String> = ["sts:GetCallerIdentity".to_string()].into();
        assert_eq!(
            preflight_actions, expected_preflight,
            "optional preflight statement must contain only sts:GetCallerIdentity"
        );
        assert!(
            !code_actions.contains("sts:GetCallerIdentity"),
            "sts:GetCallerIdentity must remain separate from DISCOVERY_IAM_ACTIONS"
        );
    }
    Ok(())
}

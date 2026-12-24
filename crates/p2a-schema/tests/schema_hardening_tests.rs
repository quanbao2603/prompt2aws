//! P1.4 Schema compatibility (`1.1 -> 1.2`, future-version rejection) and P2 YAML/JSON fuzz resilience tests.

use p2a_schema::{
    canonicalize_document, fingerprint_topology, parse_json, parse_yaml, validate_document,
};

const GOLDEN_SHORTHAND: &str =
    include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");

#[test]
fn schema_accepts_spec_revision_1_1_and_rejects_future_schema_version() {
    // 1.1 -> 1.2 compatibility: both spec_revisions parse cleanly and canonicalize to identical topology fingerprints.
    let v1_2_yaml = GOLDEN_SHORTHAND.replace("spec_revision: \"1.1\"", "spec_revision: \"1.2\"");
    let doc_1_1 = parse_yaml(GOLDEN_SHORTHAND)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc_1_2 = parse_yaml(&v1_2_yaml)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let report = validate_document(&doc_1_1);
    assert!(!report.has_errors());
    assert_eq!(
        fingerprint_topology(&canonicalize_document(&doc_1_1)).ok(),
        fingerprint_topology(&canonicalize_document(&doc_1_2)).ok()
    );

    // Future schema_version (> 1) MUST be rejected rather than silently parsed.
    let future_yaml = GOLDEN_SHORTHAND.replace("schema_version: 1", "schema_version: 99");
    assert!(
        parse_yaml(&future_yaml).is_err(),
        "future schema_version=99 must be rejected"
    );
}

#[test]
fn fuzz_resilience_malformed_and_hostile_yaml_json_never_panics() {
    let deep_brackets = format!("{}{}", "[".repeat(512), "]".repeat(512));
    let deep_braces = format!(
        "{}{}",
        "{\"a\":".repeat(256),
        "1".to_string() + &"}".repeat(256)
    );
    let huge_yaml = "a: b\n".repeat(400_000); // ~2 MiB
    let hostile_corpus: Vec<&str> = vec![
        "",
        "   \n\t\r\n",
        "\0\0\0\0",
        "---",
        ":::invalid:::yaml:::",
        "schema_version: -1\nmeta: []",
        "&a [*a, *a, *a, *a]",
        &deep_brackets,
        &deep_braces,
        &huge_yaml,
        "{\"schema_version\": 1, \"pages\": \"not-an-array\"}",
        "{\"schema_version\": 999999999999999999999}",
    ];

    for payload in hostile_corpus {
        let _ = parse_yaml(payload);
        let _ = parse_json(payload);
    }
}

#[test]
fn rejects_duplicate_yaml_keys_and_excessive_yaml_nesting_depth() {
    let dup_key_yaml =
        "schema_version: 1\nschema_version: 1\nmeta:\n  id: d1\n  title: Dup\npages: []\n";
    assert!(
        parse_yaml(dup_key_yaml).is_err(),
        "duplicate YAML mapping keys must be rejected deterministically"
    );

    let nested_map = format!(
        "schema_version: 1\nmeta:\n  id: d2\n  title: Deep\npages: []\nextensions:\n  x-deep: {}1{}",
        "{a:".repeat(40),
        "}".repeat(40)
    );
    assert!(
        parse_yaml(&nested_map).is_err(),
        "excessive YAML AST nesting depth beyond budget must be rejected"
    );
}

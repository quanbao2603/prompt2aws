//! Tests for `p2a-iac`: deterministic HCL generation, secret hygiene, and validation blocking.

use p2a_catalog::CatalogRegistry;
use p2a_iac::{generate_terraform_bundle, IacError};
use p2a_schema::{fingerprint_full, parse_yaml};
use p2a_validator::ValidatorOptions;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn golden_aws_generates_deterministic_terraform_bundle_without_mutating_doc() {
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let before_fp = fingerprint_full(&doc).ok().unwrap_or_default();
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let b1 = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let b2 = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert_eq!(b1, b2, "Terraform HCL output must be byte-deterministic");
    assert!(b1.requires_approval);
    assert!(b1.files.contains_key("providers.tf"));
    assert!(b1.files.contains_key("variables.tf"));
    assert!(b1.files.contains_key("main.tf"));
    assert!(b1.files.contains_key("outputs.tf"));
    assert!(b1
        .mapped_resources
        .iter()
        .any(|r| r.starts_with("aws_vpc.")));
    assert!(b1
        .mapped_resources
        .iter()
        .any(|r| r.starts_with("aws_s3_bucket.")));
    assert_eq!(fingerprint_full(&doc).ok().unwrap_or_default(), before_fp);
}

#[test]
fn terraform_generator_blocks_plaintext_secrets_in_variables() {
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.profiles.iac = Some(p2a_schema::profiles::IacProfileConfig {
        target: Some("terraform".to_string()),
        provider_version: None,
        variables: [(
            "db_password".to_string(),
            serde_json::Value::String("super-secret-pass-123".to_string()),
        )]
        .into_iter()
        .collect(),
    });
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let err = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default());
    assert!(matches!(err, Err(IacError::SecretDetected { .. })));
}

#[test]
fn terraform_generator_rejects_dependency_cycles_and_escapes_hcl_interpolation() {
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. HCL interpolation injection inside a mapped AWS node label MUST be escaped (`$$` and `\"`).
    if let Some(target) = doc.pages[0].topology.nodes.iter_mut().find(|n| {
        n.id == "s3_cur"
            || n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug.contains("simple-storage"))
    }) {
        target.label = r#"Inject "${file("/etc/passwd")}" safely"#.to_string();
    }
    let bundle = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let main_tf = bundle
        .files
        .get("main.tf")
        .map(String::as_str)
        .unwrap_or("");
    assert!(main_tf.contains(r#"\"$${file(\"/etc/passwd\")}\""#));
    assert!(!main_tf.contains(r#""${file("#));
    assert!(!bundle
        .files
        .get("providers.tf")
        .map(String::as_str)
        .unwrap_or("")
        .contains("access_key"));

    // 2. Circular `iac_dependency` edges MUST return `IacError::DependencyCycle`.
    let n0 = doc.pages[0].topology.nodes[0].id.clone();
    let n1 = doc.pages[0].topology.nodes[1].id.clone();
    doc.pages[0].topology.edges.push(p2a_schema::Edge {
        id: "e_cycle_1".to_string(),
        from: n0.clone(),
        to: n1.clone(),
        label: None,
        direction: p2a_schema::EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: Some(true),
        simulation_action: None,
    });
    doc.pages[0].topology.edges.push(p2a_schema::Edge {
        id: "e_cycle_2".to_string(),
        from: n1,
        to: n0,
        label: None,
        direction: p2a_schema::EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: Some(true),
        simulation_action: None,
    });
    let cycle_err = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default());
    assert!(matches!(cycle_err, Err(IacError::DependencyCycle { .. })));
}

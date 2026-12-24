use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::layout::ContainerLayoutOverride;
use p2a_schema::{parse_json, parse_yaml, to_canonical_json, to_canonical_yaml, FlowDirection};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn layout_is_byte_identical_across_repeated_runs_and_yaml_json_roundtrip() -> TestResult {
    let raw = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc = parse_yaml(raw)?;
    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    let run1 = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;
    let run2 = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;

    let json1 = serde_json::to_string(&run1)?;
    let json2 = serde_json::to_string(&run2)?;
    assert_eq!(
        json1, json2,
        "repeated layout runs must match byte-for-byte"
    );

    // YAML -> JSON -> YAML round-trip
    let as_json = to_canonical_json(&doc)?;
    let from_json = parse_json(&as_json)?;
    let as_yaml = to_canonical_yaml(&from_json)?;
    let reparsed = parse_yaml(&as_yaml)?;

    let run3 = layout_page(&reparsed, "page_main", &opts, &measurer, &|| false)?;
    assert_eq!(
        json1,
        serde_json::to_string(&run3)?,
        "YAML/JSON round-trip must not change layout result"
    );
    Ok(())
}

#[test]
fn invariant_l5_entity_declaration_permutation_produces_identical_layout() -> TestResult {
    let raw = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc_orig = parse_yaml(raw)?;
    let mut doc_perm = doc_orig.clone();

    // Reverse containers, nodes, and edges declaration order!
    doc_perm.pages[0].topology.containers.reverse();
    doc_perm.pages[0].topology.nodes.reverse();
    doc_perm.pages[0].topology.edges.reverse();

    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    let res_orig = layout_page(&doc_orig, "page_main", &opts, &measurer, &|| false)?;
    let res_perm = layout_page(&doc_perm, "page_main", &opts, &measurer, &|| false)?;

    assert_eq!(
        serde_json::to_string(&res_orig)?,
        serde_json::to_string(&res_perm)?,
        "L5 violation: permuting container/node/edge declaration order changed layout"
    );
    Ok(())
}

#[test]
fn d10_container_direction_override_applies_local_flow_while_preserving_hard_invariants(
) -> TestResult {
    let raw = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc_base = parse_yaml(raw)?;
    let mut doc_with_dir = doc_base.clone();
    doc_with_dir.pages[0].layout_overrides.containers.insert(
        "image_deploy".to_string(),
        ContainerLayoutOverride {
            direction: Some(FlowDirection::Tb),
            ..ContainerLayoutOverride::default()
        },
    );

    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    let r1 = layout_page(&doc_base, "page_main", &opts, &measurer, &|| false)?;
    let r2 = layout_page(&doc_with_dir, "page_main", &opts, &measurer, &|| false)?;

    // Topology fingerprint stays identical while full fingerprint reflects the override.
    assert_eq!(r1.topology_fingerprint, r2.topology_fingerprint);
    assert_ne!(r1.full_fingerprint, r2.full_fingerprint);
    // 2F.1 applies local TB direction inside `image_deploy` and preserves 7/7 hard invariants = 0!
    assert_ne!(
        r1.containers["image_deploy"].outer_rect,
        r2.containers["image_deploy"].outer_rect
    );
    assert_eq!(r2.quality.hard, p2a_layout::HardQualityMetrics::default());
    Ok(())
}

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use p2a_layout::{
    layout_page, ApproxTextMeasurer, HardQualityMetrics, LayoutOptions, LayoutResult,
    SoftQualityMetrics, LAYOUT_ENGINE_VERSION,
};
use p2a_schema::{parse_yaml, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};
use serde::{Deserialize, Serialize};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const BLESS_COMMAND: &str = "P2A_BLESS=1 cargo test -p p2a-layout --test golden_layout";

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct LayoutSnapshotEnvelope {
    generated_by: String,
    source_fixture: String,
    schema_version: u32,
    spec_revision: String,
    layout_version: u32,
    topology_fingerprint: String,
    full_fingerprint: String,
    options_hash: String,
    result: LayoutResult,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct FixtureBaselineEntry {
    hard: HardQualityMetrics,
    soft: SoftQualityMetrics,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct BaselineMetricsFile {
    generated_by: String,
    schema_version: u32,
    spec_revision: String,
    layout_version: u32,
    engine_version: u32,
    fixtures: BTreeMap<String, FixtureBaselineEntry>,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
fn golden_fixtures_satisfy_hard_invariants_qualitative_checks_and_baseline_ratchet() -> TestResult {
    let bless = env::var("P2A_BLESS").ok().as_deref() == Some("1");
    let root = repo_root();
    let layout_fixtures_dir = root.join("fixtures").join("layout");
    let baseline_path = layout_fixtures_dir.join("baseline.metrics.json");

    let cases = [
        (
            "aws-workload-discovery",
            "fixtures/schema/aws-workload-discovery.p2a.yaml",
        ),
        (
            "logical-architecture",
            "fixtures/schema/logical-architecture.p2a.yaml",
        ),
        (
            "shorthand-single-page",
            "fixtures/schema/shorthand-single-page.p2a.yaml",
        ),
    ];

    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    let mut computed_baselines: BTreeMap<String, FixtureBaselineEntry> = BTreeMap::new();
    let mut golden1_result: Option<LayoutResult> = None;

    for (name, rel_source) in cases {
        let raw = fs::read_to_string(root.join(rel_source))?;
        let doc = parse_yaml(&raw)?;
        let page_id = doc
            .pages
            .first()
            .map(|p| p.id.clone())
            .ok_or_else(|| format!("fixture '{name}' has zero pages"))?;
        let res = layout_page(&doc, &page_id, &opts, &measurer, &|| false)?;

        // 1) All 7 hard invariants + DQA-3 edge-label collision counters MUST equal 0 on every golden fixture.
        assert_eq!(
            res.quality.hard.total_violations(),
            0,
            "golden fixture '{name}' violated hard invariants: {:?}",
            res.quality.hard
        );
        assert_eq!(res.quality.edge_label_body_overlaps, 0);
        assert_eq!(res.quality.edge_label_header_overlaps, 0);
        assert_eq!(res.quality.edge_label_annotation_overlaps, 0);
        assert_eq!(res.quality.edge_label_label_overlaps, 0);
        assert_eq!(res.quality.edge_label_foreign_wire_overlaps, 0);
        assert_eq!(res.quality.edge_label_own_wire_non_anchor_overlaps, 0);
        assert_eq!(res.quality.missing_visible_edge_labels, 0);
        assert!(!res.quality.label_search_budget_exhausted);

        let envelope = LayoutSnapshotEnvelope {
            generated_by: BLESS_COMMAND.to_string(),
            source_fixture: rel_source.to_string(),
            schema_version: CURRENT_SCHEMA_VERSION,
            spec_revision: CURRENT_SPEC_REVISION.to_string(),
            layout_version: LAYOUT_ENGINE_VERSION,
            topology_fingerprint: res.topology_fingerprint.clone(),
            full_fingerprint: res.full_fingerprint.clone(),
            options_hash: res.options_hash.clone(),
            result: res.clone(),
        };

        let snap_path = layout_fixtures_dir.join(format!("{name}.layout.json"));
        let serialized = serde_json::to_string_pretty(&envelope)?;

        if bless {
            fs::create_dir_all(&layout_fixtures_dir)?;
            fs::write(&snap_path, format!("{serialized}\n"))?;
        } else {
            let expected_raw = fs::read_to_string(&snap_path).map_err(|err| {
                format!(
                    "missing golden snapshot '{}' (run `{BLESS_COMMAND}`): {err}",
                    snap_path.display()
                )
            })?;
            let expected: LayoutSnapshotEnvelope = serde_json::from_str(&expected_raw)?;
            assert_eq!(
                envelope, expected,
                "golden layout snapshot mismatch for '{name}' (if intentional, run `{BLESS_COMMAND}`)"
            );
        }

        computed_baselines.insert(
            name.to_string(),
            FixtureBaselineEntry {
                hard: res.quality.hard.clone(),
                soft: res.quality.soft.clone(),
            },
        );

        if name == "aws-workload-discovery" {
            golden1_result = Some(res);
        }
    }

    // 2) Qualitative expectations for Golden Fixture #1 (Section 6.3).
    let g1 = golden1_result.ok_or("missing golden1 result")?;
    let users = &g1.nodes["users"];
    let aws_cloud = &g1.containers["aws_cloud"];
    assert!(
        !aws_cloud.outer_rect.contains_rect(users.total_bounds()),
        "users must sit outside aws_cloud"
    );
    assert!(
        users.body_rect.right() <= aws_cloud.outer_rect.x,
        "users must sit to the left of aws_cloud in LR flow"
    );
    assert!(aws_cloud
        .outer_rect
        .contains_rect(g1.containers["vpc_main"].outer_rect));
    assert!(g1.containers["vpc_main"]
        .outer_rect
        .contains_rect(g1.containers["priv_subnet"].outer_rect));
    assert!(g1.containers["priv_subnet"]
        .outer_rect
        .contains_rect(g1.containers["data_comp"].outer_rect));
    assert!(g1.containers["priv_subnet"]
        .outer_rect
        .contains_rect(g1.containers["discovery_comp"].outer_rect));
    // Chain CloudFront -> S3 -> WAF -> AppSync flows left-to-right.
    assert!(g1.nodes["cloudfront"].body_rect.x < g1.nodes["s3_web_ui"].body_rect.x);
    assert!(g1.nodes["s3_web_ui"].body_rect.x < g1.nodes["waf"].body_rect.x);
    assert!(g1.nodes["waf"].body_rect.x < g1.nodes["appsync"].body_rect.x);
    // e09 ends directly on storage_mgmt border.
    let e09 = &g1.edges["e09"];
    let e09_end = *e09.points.last().ok_or("e09 missing endpoint")?;
    let storage_rect = g1.containers["storage_mgmt"].outer_rect;
    let on_border = (e09_end.x == storage_rect.x || e09_end.x == storage_rect.right())
        && e09_end.y >= storage_rect.y
        && e09_end.y <= storage_rect.bottom()
        || (e09_end.y == storage_rect.y || e09_end.y == storage_rect.bottom())
            && e09_end.x >= storage_rect.x
            && e09_end.x <= storage_rect.right();
    assert!(
        on_border,
        "e09 endpoint {e09_end:?} must land on storage_mgmt border {storage_rect:?}"
    );

    // 3) Baseline ratchet check (H9: real runtime values only, never fake zeros).
    let baseline_file = BaselineMetricsFile {
        generated_by: BLESS_COMMAND.to_string(),
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        layout_version: LAYOUT_ENGINE_VERSION,
        engine_version: LAYOUT_ENGINE_VERSION,
        fixtures: computed_baselines,
    };

    if bless {
        fs::create_dir_all(&layout_fixtures_dir)?;
        let raw = serde_json::to_string_pretty(&baseline_file)?;
        fs::write(&baseline_path, format!("{raw}\n"))?;
    } else {
        let raw = fs::read_to_string(&baseline_path).map_err(|err| {
            format!(
                "missing baseline metrics '{}' (run `{BLESS_COMMAND}`): {err}",
                baseline_path.display()
            )
        })?;
        let expected: BaselineMetricsFile = serde_json::from_str(&raw)?;
        for (name, actual) in &baseline_file.fixtures {
            let base = expected
                .fixtures
                .get(name)
                .ok_or_else(|| format!("fixture '{name}' missing from baseline.metrics.json"))?;
            assert!(
                actual.hard.is_clean(),
                "fixture '{name}' broke hard invariants"
            );
            assert!(
                actual.soft.edge_crossings <= base.soft.edge_crossings,
                "fixture '{name}' regressed edge_crossings ({} > {})",
                actual.soft.edge_crossings,
                base.soft.edge_crossings
            );
            assert!(
                actual.soft.total_bends <= base.soft.total_bends,
                "fixture '{name}' regressed total_bends ({} > {})",
                actual.soft.total_bends,
                base.soft.total_bends
            );
            assert!(
                actual.soft.total_edge_length <= base.soft.total_edge_length,
                "fixture '{name}' regressed total_edge_length ({} > {})",
                actual.soft.total_edge_length,
                base.soft.total_edge_length
            );
            assert!(
                actual.soft.bounds_area <= base.soft.bounds_area,
                "fixture '{name}' regressed bounds_area ({} > {})",
                actual.soft.bounds_area,
                base.soft.bounds_area
            );
            assert!(
                actual.soft.label_overlaps <= base.soft.label_overlaps,
                "fixture '{name}' regressed label_overlaps"
            );
            assert!(
                actual.soft.fallback_routes <= base.soft.fallback_routes,
                "fixture '{name}' regressed fallback_routes"
            );
            assert!(
                actual.soft.unresolved_overlaps <= base.soft.unresolved_overlaps,
                "fixture '{name}' regressed unresolved_overlaps"
            );
            let actual_ar_dist = actual.soft.aspect_ratio_permille.abs_diff(1600);
            let base_ar_dist = base.soft.aspect_ratio_permille.abs_diff(1600);
            assert!(
                actual_ar_dist <= base_ar_dist,
                "fixture '{name}' regressed aspect ratio distance from 16:10 ({actual_ar_dist} > {base_ar_dist})"
            );
        }
    }

    Ok(())
}

#[test]
fn micro_fixtures_cover_linear_nested_backedge_selfloop_isolated_empty_and_long_label() -> TestResult
{
    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    let micro_yamls = [
        // 1. Linear chain
        r#"
schema_version: 1
meta: { id: "micro_linear", title: "Linear" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      nodes:
        - { id: "a", label: "A" }
        - { id: "b", label: "B" }
        - { id: "c", label: "C" }
      edges:
        - { id: "e1", from: "a", to: "b" }
        - { id: "e2", from: "b", to: "c" }
"#,
        // 2. Two nested clusters + cross edge + back edge
        r#"
schema_version: 1
meta: { id: "micro_nested_back", title: "NestedBack" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      containers:
        - { id: "c1", kind: "component_group", label: "Left" }
        - { id: "c2", kind: "component_group", label: "Right" }
      nodes:
        - { id: "a", label: "A", parent: "c1" }
        - { id: "b", label: "B", parent: "c2" }
      edges:
        - { id: "e1", from: "a", to: "b", label: "req" }
        - { id: "e2", from: "b", to: "a", label: "resp" }
"#,
        // 3. Self-loop + isolated node + empty container + very long label
        r#"
schema_version: 1
meta: { id: "micro_edge_cases", title: "EdgeCases" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      containers:
        - { id: "empty_box", kind: "vpc", label: "Empty VPC" }
      nodes:
        - { id: "loop_node", label: "Self Looping Worker Service With An Extremely Verbose Multi Word Label Description For Testing Wrapping" }
        - { id: "solo", label: "Isolated" }
      edges:
        - { id: "e_self", from: "loop_node", to: "loop_node", label: "retry" }
"#,
    ];

    for (idx, raw) in micro_yamls.iter().enumerate() {
        let doc = parse_yaml(raw)?;
        let res = layout_page(&doc, "p1", &opts, &measurer, &|| false)?;
        assert!(
            res.quality.hard.is_clean(),
            "micro fixture #{idx} failed hard invariants: {:?}",
            res.quality.hard
        );
    }
    Ok(())
}

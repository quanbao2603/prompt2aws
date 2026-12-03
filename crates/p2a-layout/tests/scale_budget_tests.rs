//! P2 Scale, determinism, and 1,000-node resource-budget ceiling tests.

use std::time::Instant;

use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutLimits, LayoutOptions};
use p2a_schema::parse_yaml;

fn build_synthetic_aws_yaml(node_count: usize, with_edges: bool) -> String {
    let mut yaml = String::from(
        r#"schema_version: 1
spec_revision: "1.1"
meta:
  id: "scale_bench_doc"
  title: "Scale Benchmark"
  default_region: "us-east-1"
direction: "LR"
topology:
  containers:
    - id: "aws_cloud"
      kind: "aws_cloud"
      label: "Scale AWS Cloud"
"#,
    );

    let group_count = 6;
    for g in 0..group_count {
        yaml.push_str(&format!(
            "    - id: \"tier_{g}\"\n      kind: \"component_group\"\n      label: \"Tier Group {g}\"\n      parent: \"aws_cloud\"\n"
        ));
    }

    yaml.push_str("  nodes:\n");
    for i in 0..node_count {
        let g = i % group_count;
        yaml.push_str(&format!(
            "    - id: \"svc_{i:04}\"\n      label: \"Lambda Worker {i}\"\n      parent: \"tier_{g}\"\n      catalog_ref:\n        catalog_id: \"aws-icons\"\n        entry_id: \"service:compute:aws-lambda\"\n        kind: \"service\"\n        category: \"compute\"\n        slug: \"aws-lambda\"\n"
        ));
    }

    yaml.push_str("  edges:\n");
    if with_edges {
        for i in 1..node_count {
            if i % 6 == 0 {
                yaml.push_str(&format!(
                    "    - id: \"edge_{i:04}\"\n      from: \"svc_{:04}\"\n      to: \"svc_{i:04}\"\n      relation: \"event_trigger\"\n",
                    i - 1
                ));
            }
        }
    }
    yaml
}

#[test]
fn layout_120_node_aws_topology_is_deterministic_and_enforces_1000_node_budget() {
    // 1. 120-node multi-container AWS topology completes cleanly & deterministically in debug mode.
    let yaml_120 = build_synthetic_aws_yaml(120, true);
    let doc_120 = parse_yaml(&yaml_120).ok().unwrap_or_else(|| unreachable!());
    let page_id = doc_120.pages[0].id.clone();
    let opts = LayoutOptions::default();

    let start = Instant::now();
    let run1 = layout_page(&doc_120, &page_id, &opts, &ApproxTextMeasurer, &|| false)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let elapsed = start.elapsed();

    let run2 = layout_page(&doc_120, &page_id, &opts, &ApproxTextMeasurer, &|| false)
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert_eq!(run1.nodes.len(), 120);
    assert_eq!(run1.quality.hard.node_overlaps, 0);
    assert_eq!(
        serde_json::to_string(&run1).ok(),
        serde_json::to_string(&run2).ok(),
        "120-node layout must be byte-for-byte deterministic"
    );
    assert!(
        elapsed.as_secs() < 15,
        "120-node debug layout exceeded 15s budget: {elapsed:?}"
    );

    // 2. 1,001-node topology exceeding a 1,000-node resource budget MUST be rejected fast without hanging.
    let yaml_1001 = build_synthetic_aws_yaml(1001, false);
    let doc_1001 = parse_yaml(&yaml_1001)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let capped_opts = LayoutOptions {
        limits: LayoutLimits {
            max_nodes: 1000,
            ..LayoutLimits::default()
        },
        ..LayoutOptions::default()
    };
    let rejected = layout_page(
        &doc_1001,
        &doc_1001.pages[0].id,
        &capped_opts,
        &ApproxTextMeasurer,
        &|| false,
    );
    assert!(
        rejected.is_err(),
        "topology exceeding max_nodes=1000 budget must be rejected cleanly"
    );
}

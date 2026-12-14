//! Acceptance tests for `CORE-P1-1`: A* scratch reuse, precomputed masks, and multi-page layout_document.

use std::time::Instant;

use p2a_layout::{layout_document, layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn build_45_node_65_edge_yaml() -> String {
    let mut yaml = String::from(
        r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "core_p1_bench"
  title: "45 Node 65 Edge Benchmark"
  default_region: "us-east-1"
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
        - id: "vpc_main"
          kind: "vpc"
          label: "Main VPC"
          parent: "aws_cloud"
        - id: "az_a"
          kind: "availability_zone"
          label: "AZ A"
          parent: "vpc_main"
        - id: "az_b"
          kind: "availability_zone"
          label: "AZ B"
          parent: "vpc_main"
        - id: "sub_a"
          kind: "private_subnet"
          label: "Private Subnet A"
          parent: "az_a"
        - id: "sub_b"
          kind: "private_subnet"
          label: "Private Subnet B"
          parent: "az_b"
      nodes:
"#,
    );

    let parents = ["sub_a", "sub_b", "aws_cloud"];
    for i in 0..45 {
        let p = parents[i / 15];
        yaml.push_str(&format!(
            "        - id: \"n_{i:02}\"\n          label: \"Service {i}\"\n          parent: \"{p}\"\n          catalog_ref:\n            catalog_id: \"aws-icons\"\n            entry_id: \"service:compute:aws-lambda\"\n            kind: \"service\"\n            category: \"compute\"\n            slug: \"aws-lambda\"\n"
        ));
    }

    yaml.push_str("      edges:\n");
    let mut edge_idx = 0usize;
    for i in 0..44 {
        yaml.push_str(&format!(
            "        - id: \"e_{edge_idx:03}\"\n          from: \"n_{i:02}\"\n          to: \"n_{:02}\"\n          relation: \"traffic\"\n",
            i + 1
        ));
        edge_idx += 1;
    }
    for (base, count) in [(0usize, 7usize), (15, 7), (30, 7)] {
        for j in 0..count {
            let src = base + j;
            let dst = src + 2;
            yaml.push_str(&format!(
                "        - id: \"e_{edge_idx:03}\"\n          from: \"n_{src:02}\"\n          to: \"n_{dst:02}\"\n          relation: \"event_trigger\"\n"
            ));
            edge_idx += 1;
        }
    }

    yaml.push_str(
        r#"  - id: "page_dr"
    name: "DR"
    direction: "TB"
    topology:
      containers:
        - id: "dr_cloud"
          kind: "aws_cloud"
          label: "DR Cloud"
      nodes:
        - id: "dr_api"
          label: "DR API"
          parent: "dr_cloud"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:networking:amazon-api-gateway"
            kind: "service"
            category: "networking"
            slug: "amazon-api-gateway"
        - id: "dr_fn"
          label: "DR Worker"
          parent: "dr_cloud"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            category: "compute"
            slug: "aws-lambda"
      edges:
        - id: "e_dr_1"
          from: "dr_api"
          to: "dr_fn"
          relation: "traffic"
"#,
    );
    yaml
}

#[test]
fn large_diagram_45_nodes_65_edges_preserves_hard_metrics_and_multipage_determinism() -> TestResult
{
    let doc = parse_yaml(&build_45_node_65_edge_yaml())?;
    assert_eq!(doc.pages[0].topology.nodes.len(), 45);
    assert_eq!(doc.pages[0].topology.edges.len(), 65);

    let opts = LayoutOptions::default();
    let t0 = Instant::now();
    let all_pages = layout_document(&doc, &opts, &ApproxTextMeasurer, &|| false)?;
    let elapsed = t0.elapsed();
    assert_eq!(all_pages.len(), 2);

    let main_single = layout_page(&doc, "page_main", &opts, &ApproxTextMeasurer, &|| false)?;
    assert_eq!(all_pages[0], main_single);

    let hard = &all_pages[0].quality.hard;
    assert_eq!(hard.node_overlaps, 0);
    assert_eq!(hard.containment_violations, 0);
    assert_eq!(hard.sibling_container_overlaps, 0);
    assert_eq!(hard.edge_node_intersections, 0);
    assert_eq!(hard.non_orthogonal_segments, 0);
    assert_eq!(hard.collinear_edge_overlaps, 0);
    assert_eq!(hard.non_finite_or_overflow, 0);
    assert!(
        elapsed.as_secs_f64() < 10.0,
        "45-node/65-edge layout took {:?}",
        elapsed
    );
    Ok(())
}

use std::collections::BTreeMap;

use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, Container, ContainerKind, DocumentMeta, Edge,
    EdgeDirection, FlowDirection, Node, NodeKind, Topology, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Self-contained deterministic xorshift64 PRNG (zero `rand` / `proptest` dependency).
struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, upper_exclusive: usize) -> usize {
        if upper_exclusive == 0 {
            return 0;
        }
        (self.next_u64() as usize) % upper_exclusive
    }
}

fn generate_random_compound_doc(
    seed: u64,
    num_containers: usize,
    num_nodes: usize,
    num_edges: usize,
) -> ArchitectureDocument {
    let mut rng = XorShift64(seed.max(1));
    let mut containers = Vec::with_capacity(num_containers);
    let mut depth_of: BTreeMap<String, usize> = BTreeMap::new();

    for i in 0..num_containers {
        let id = format!("c{i:02}");
        let parent = if i > 0 && rng.range(3) != 0 {
            let candidates: Vec<&Container> = containers
                .iter()
                .filter(|c: &&Container| depth_of.get(&c.id).copied().unwrap_or(0) < 4)
                .collect();
            if candidates.is_empty() {
                None
            } else {
                Some(candidates[rng.range(candidates.len())].id.clone())
            }
        } else {
            None
        };
        let d = parent
            .as_ref()
            .and_then(|p| depth_of.get(p).copied())
            .map(|pd| pd + 1)
            .unwrap_or(0);
        depth_of.insert(id.clone(), d);

        let kind = match rng.range(4) {
            0 => ContainerKind::ComponentGroup,
            1 => ContainerKind::Vpc,
            2 => ContainerKind::PrivateSubnet,
            _ => ContainerKind::Region,
        };
        containers.push(Container {
            id: id.clone(),
            kind,
            label: format!("Container {i}"),
            subtitle: None,
            parent,
            icon_ref: None,
            border_style: None,
            metadata: Default::default(),
            iac: None,
            aws_ref: None,
        });
    }

    let mut nodes = Vec::with_capacity(num_nodes);
    for i in 0..num_nodes {
        let id = format!("n{i:03}");
        let parent = if !containers.is_empty() && rng.range(5) != 0 {
            Some(containers[rng.range(containers.len())].id.clone())
        } else {
            None
        };
        nodes.push(Node {
            id: id.clone(),
            kind: if rng.range(4) == 0 {
                NodeKind::Resource
            } else {
                NodeKind::Service
            },
            label: format!("Service Node {i}"),
            subtitle: None,
            parent,
            catalog_ref: None,
            icon_ref: None,
            metadata: Default::default(),
            iac: None,
            pricing: None,
            simulation: None,
            aws_ref: None,
            custom_data: Default::default(),
        });
    }

    let mut edges = Vec::with_capacity(num_edges);
    if !nodes.is_empty() {
        for i in 0..num_edges {
            let from = nodes[rng.range(nodes.len())].id.clone();
            let to = if !containers.is_empty() && rng.range(10) == 0 {
                // Include node -> container edges!
                containers[rng.range(containers.len())].id.clone()
            } else {
                nodes[rng.range(nodes.len())].id.clone()
            };
            edges.push(Edge {
                id: format!("e{i:03}"),
                from,
                to,
                label: if rng.range(4) == 0 {
                    Some(format!("flow {i}"))
                } else {
                    None
                },
                description: None,
                direction: EdgeDirection::OneWay,
                relation: None,
                style: None,
                iac_dependency: None,
                simulation_action: None,
            });
        }
    }

    let direction = match rng.range(4) {
        0 => FlowDirection::Lr,
        1 => FlowDirection::Tb,
        2 => FlowDirection::Rl,
        _ => FlowDirection::Bt,
    };

    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 1,
        meta: DocumentMeta {
            id: format!("prop_seed_{seed}"),
            title: format!("Property Seed {seed}"),
            description: None,
            default_region: None,
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Main".to_string(),
            direction,
            profiles: vec!["logical".to_string()],
            topology: Topology {
                containers,
                nodes,
                edges,
                annotations: Vec::new(),
            },
            layout_overrides: Default::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    }
}

#[test]
fn seeded_hierarchical_graphs_satisfy_all_hard_invariants_and_determinism() -> TestResult {
    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    for seed in 1u64..=15 {
        let num_containers = ((seed as usize) % 7) + 2;
        let num_nodes = ((seed as usize) * 3 % 25) + 6;
        let num_edges = num_nodes + ((seed as usize) % 10);
        let doc =
            generate_random_compound_doc(seed * 97 + 13, num_containers, num_nodes, num_edges);

        let r1 = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;
        let r2 = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;

        assert_eq!(
            serde_json::to_string(&r1)?,
            serde_json::to_string(&r2)?,
            "seed {seed} must be deterministic"
        );
        assert_eq!(
            r1.quality.hard.node_overlaps, 0,
            "seed {seed} had node overlaps"
        );
        assert_eq!(
            r1.quality.hard.containment_violations, 0,
            "seed {seed} had containment violations"
        );
        assert_eq!(
            r1.quality.hard.sibling_container_overlaps, 0,
            "seed {seed} had sibling container overlaps"
        );
        assert_eq!(
            r1.quality.hard.non_orthogonal_segments, 0,
            "seed {seed} had non-orthogonal segments"
        );
        assert_eq!(
            r1.quality.hard.non_finite_or_overflow, 0,
            "seed {seed} had coordinate overflow"
        );
        assert_eq!(
            r1.quality.hard.edge_node_intersections, 0,
            "seed {seed} had edge_node_intersections: {:?}",
            r1.quality.hard
        );
    }
    Ok(())
}

#[test]
fn large_synthetic_graph_completes_within_limits_and_produces_clean_geometry() -> TestResult {
    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();
    let doc = generate_random_compound_doc(42_001, 10, 80, 95);

    let res = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;
    assert_eq!(res.nodes.len(), 80);
    assert_eq!(res.quality.hard.node_overlaps, 0);
    assert_eq!(res.quality.hard.containment_violations, 0);
    assert_eq!(res.quality.hard.sibling_container_overlaps, 0);
    assert_eq!(res.quality.hard.non_orthogonal_segments, 0);
    assert_eq!(res.quality.hard.non_finite_or_overflow, 0);

    #[cfg(feature = "debug-svg")]
    {
        let svg = p2a_layout::render_debug_svg(&res);
        assert!(svg.contains("GENERATED DEBUG WIREFRAME BY p2a-layout"));
        assert!(
            !svg.contains("<foreignObject"),
            "debug-svg must never emit <foreignObject>"
        );
    }

    Ok(())
}

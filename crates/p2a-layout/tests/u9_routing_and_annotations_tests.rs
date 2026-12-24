use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions, Segment};
use p2a_schema::layout::EdgeRoutingStyle;
use p2a_schema::{parse_yaml, AnnotationKind};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn per_edge_routing_style_propagates_while_keeping_orthogonal_geometry() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u9_edge_routing", title: "U9 Edge Routing" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "a", label: "Alpha" }
        - { id: "b", label: "Beta" }
        - { id: "c", label: "Gamma" }
      edges:
        - { id: "e_ab", from: "a", to: "b", label: "default" }
        - { id: "e_bc", from: "b", to: "c", label: "curved" }
        - { id: "e_ac", from: "a", to: "c", label: "straight" }
    layout_overrides:
      edges:
        e_bc:
          routing_style: bezier
        e_ac:
          routing_style: straight
"#,
    )?;

    let res = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    assert_eq!(res.quality.hard.non_orthogonal_segments, 0);
    assert!(res.quality.hard.is_clean());
    assert_eq!(res.edges["e_ab"].routing_style, None);
    assert_eq!(
        res.edges["e_bc"].routing_style,
        Some(EdgeRoutingStyle::Bezier)
    );
    assert_eq!(
        res.edges["e_ac"].routing_style,
        Some(EdgeRoutingStyle::Straight)
    );
    Ok(())
}

#[test]
fn annotations_preserve_kind_split_multiline_legend_and_avoid_nodes_and_wires() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u9_annotations", title: "U9 Annotations" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "n1", label: "API Gateway" }
        - { id: "n2", label: "Lambda" }
        - { id: "n3", label: "DynamoDB" }
      edges:
        - { id: "e1", from: "n1", to: "n2", label: "invoke" }
        - { id: "e2", from: "n2", to: "n3", label: "write" }
      annotations:
        - id: "note_1"
          kind: "note"
          text: "Sticky note text"
          attach_to: "n1"
        - id: "callout_1"
          kind: "callout"
          text: "Latency SLO < 150ms"
          attach_to: "n2"
        - id: "legend_1"
          kind: "legend"
          text: "Blue = Public Edge\nGreen = Compute\nPurple = Persistence\nOrange = Async"
"#,
    )?;

    let res = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    assert!(res.quality.hard.is_clean());
    assert_eq!(res.quality.edge_label_annotation_overlaps, 0);

    let note = &res.annotations["note_1"];
    assert_eq!(note.kind, AnnotationKind::Note);

    let callout = &res.annotations["callout_1"];
    assert_eq!(callout.kind, AnnotationKind::Callout);
    assert!(callout.rect.w >= 200);

    let legend = &res.annotations["legend_1"];
    assert_eq!(legend.kind, AnnotationKind::Legend);
    assert_eq!(
        legend.lines,
        vec![
            "Blue = Public Edge",
            "Green = Compute",
            "Purple = Persistence",
            "Orange = Async"
        ]
    );
    assert!(legend.rect.w >= 180 && legend.rect.w <= 320);

    // Unpinned Legend must sit cleanly below nodes and never overlap any node or other annotation.
    for node in res.nodes.values() {
        assert!(!legend.rect.intersects_strict(node.total_bounds()));
        assert!(!note.rect.intersects_strict(node.total_bounds()));
        assert!(!callout.rect.intersects_strict(node.total_bounds()));
    }
    assert!(!legend.rect.intersects_strict(note.rect));
    assert!(!legend.rect.intersects_strict(callout.rect));

    // Auto-routed wires must avoid annotation rectangles.
    for edge in res.edges.values() {
        for win in edge.points.windows(2) {
            let seg = Segment::new(win[0], win[1]);
            for ann in res.annotations.values() {
                assert!(
                    !seg.orthogonal_intersects_rect_interior(ann.rect),
                    "edge {} crossed annotation {}",
                    edge.id,
                    ann.id
                );
            }
        }
    }
    Ok(())
}

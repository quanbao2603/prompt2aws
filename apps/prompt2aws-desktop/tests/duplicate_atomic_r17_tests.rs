//! Desktop IPC contract tests for `F-R17-05` (`cmd_duplicate_elements_atomic`).

use p2a_application::{DuplicateElementsRequest, DuplicatePinRect, DuplicateSnapshotPayload};
use p2a_infrastructure::AppContainer;
use p2a_schema::{parse_yaml, ArchitectureDocument, NodeIacSlot, NodePricingSlot};
use prompt2aws_desktop::DesktopIpcBridge;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn desktop_cmd_duplicate_elements_atomic_preserves_canonical_fields_and_pins(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_desktop_dup_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let bridge = DesktopIpcBridge::from_container(&container);

    let mut doc: ArchitectureDocument = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "desktop_dup_doc".to_string();
    doc.pages[0].topology.nodes[0].iac = Some(NodeIacSlot {
        resource_type: Some("aws_lb".to_string()),
        resource_name: Some("alb_main".to_string()),
        custom_args: Default::default(),
    });
    doc.pages[0].topology.nodes[0].pricing = Some(NodePricingSlot {
        region: Some("us-east-1".to_string()),
        sku: Some("ALB_HOUR".to_string()),
        unit: Some("hours".to_string()),
        quantity: Some(730.0),
        usage_profile: Default::default(),
    });
    doc.pages[0].topology.nodes[0]
        .custom_data
        .insert("cost_center".to_string(), serde_json::json!("finops"));

    assert!(bridge.cmd_save_document(None, &doc, "init").ok);
    let target_node = doc.pages[0].topology.nodes[0].clone();
    let mut pins = std::collections::BTreeMap::new();
    pins.insert(
        target_node.id.clone(),
        DuplicatePinRect {
            x: 50.0,
            y: 60.0,
            w: None,
            h: None,
        },
    );

    let dup = bridge.cmd_duplicate_elements_atomic(
        "desktop_dup_doc",
        &DuplicateElementsRequest {
            expected_document_revision: 0,
            source_page_id: Some("page_main".to_string()),
            target_page_id: Some("page_main".to_string()),
            selected_container_ids: vec![],
            selected_node_ids: vec![target_node.id.clone()],
            snapshot: Some(DuplicateSnapshotPayload {
                containers: vec![],
                nodes: vec![target_node.clone()],
                edges: vec![],
                pin_positions: pins,
            }),
            offset_x: 40.0,
            offset_y: 40.0,
            paste_count: 1,
            request_id: Some("desk-dup-1".to_string()),
        },
    );
    assert!(dup.ok);
    let data = dup.data.ok_or("missing dup data")?;
    assert_eq!(data["summary"]["document_revision"], 1);
    let new_id = data["id_map"][&target_node.id]
        .as_str()
        .ok_or("missing new id")?;
    let copied = data["document"]["pages"][0]["topology"]["nodes"]
        .as_array()
        .ok_or("missing nodes array")?
        .iter()
        .find(|n| n["id"] == new_id)
        .ok_or("missing copied node")?;
    assert_eq!(copied["iac"]["resource_name"], "alb_main");
    assert_eq!(copied["pricing"]["sku"], "ALB_HOUR");
    assert_eq!(copied["custom_data"]["cost_center"], "finops");
    assert_eq!(
        data["document"]["pages"][0]["layout_overrides"]["nodes"][new_id]["x"],
        90.0
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

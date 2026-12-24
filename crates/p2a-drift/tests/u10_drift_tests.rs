use std::collections::BTreeMap;

use p2a_drift::{
    compare_diagram_with_source, normalize_document_to_source_graph,
    propose_source_to_diagram_patch, ArchitectureSourceKind, DriftKind, PatchActor,
    SourceOfTruthPolicy, TRACKED_SEMANTIC_FIELDS,
};
use p2a_schema::layout::{LayoutOverrides, NodeLayoutOverride};
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container, ContainerKind,
    DocumentMeta, FlowDirection, Node, NodeIacSlot, NodeKind, Topology,
};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;
use serde_json::{json, Value};

fn meta(pairs: Vec<(&str, Value)>) -> BTreeMap<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn make_node(
    id: &str,
    label: &str,
    slug: &str,
    entry_id: &str,
    tf_type: &str,
    tf_name: &str,
    metadata: BTreeMap<String, Value>,
) -> Node {
    Node {
        id: id.to_string(),
        kind: NodeKind::Service,
        label: label.to_string(),
        subtitle: None,
        parent: Some("aws_cloud".to_string()),
        catalog_ref: Some(CatalogRef {
            catalog_id: "aws-icons".to_string(),
            entry_id: entry_id.to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("aws".to_string()),
            slug: slug.to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata,
        iac: Some(NodeIacSlot {
            resource_type: Some(tf_type.to_string()),
            resource_name: Some(tf_name.to_string()),
            custom_args: BTreeMap::new(),
        }),
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }
}

fn wrap_doc(id: &str, rev: u64, nodes: Vec<Node>, layout: LayoutOverrides) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: rev,
        meta: DocumentMeta {
            id: id.to_string(),
            title: "U10 Drift Doc".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        profiles: DocumentProfiles::default(),
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Main".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers: vec![Container {
                    id: "aws_cloud".to_string(),
                    kind: ContainerKind::AwsCloud,
                    label: "AWS Cloud".to_string(),
                    subtitle: None,
                    parent: None,
                    icon_ref: None,
                    border_style: None,
                    metadata: BTreeMap::new(),
                    iac: None,
                    aws_ref: None,
                }],
                nodes,
                edges: Vec::new(),
                annotations: Vec::new(),
            },
            layout_overrides: layout,
            projections: PageProjections::default(),
        }],
        extensions: BTreeMap::new(),
    }
}

#[test]
fn tracked_semantic_fields_cover_all_u10_canonical_keys_and_aliases_align() -> Result<(), String> {
    assert!(TRACKED_SEMANTIC_FIELDS.len() >= 16);
    for expected in [
        "guardrail_id",
        "guardrails_enabled",
        "invocation_logging_enabled",
        "logging_destination",
        "max_tokens_budget",
        "authorizer_type",
        "throttling_rate_limit",
        "throttling_burst_limit",
        "origin_access_control",
        "oac_enabled",
        "oac_bucket_policy",
        "waf_web_acl_id",
        "waf_enabled",
        "az_count",
        "desired_count",
        "subnet_ids",
    ] {
        assert!(
            TRACKED_SEMANTIC_FIELDS.contains(&expected),
            "Missing tracked field: {expected}"
        );
    }

    let diagram = wrap_doc(
        "alias-diag",
        1,
        vec![
            make_node(
                "cdn_1",
                "CDN",
                "amazon-cloudfront",
                "service:networking-content-delivery:amazon-cloudfront",
                "aws_cloudfront_distribution",
                "cdn",
                meta(vec![
                    ("origin_access_control", json!("oac-main")),
                    ("waf_web_acl_id", json!("acl-123")),
                ]),
            ),
            make_node(
                "api_1",
                "API",
                "amazon-api-gateway",
                "service:networking-content-delivery:amazon-api-gateway",
                "aws_apigatewayv2_api",
                "api",
                meta(vec![("authorizer_type", json!("COGNITO"))]),
            ),
        ],
        LayoutOverrides::default(),
    );

    let source = wrap_doc(
        "alias-src",
        0,
        vec![
            make_node(
                "tf_cdn",
                "CDN TF",
                "amazon-cloudfront",
                "service:networking-content-delivery:amazon-cloudfront",
                "aws_cloudfront_distribution",
                "cdn",
                meta(vec![
                    ("origin_access_control_id", json!("oac-main")),
                    ("web_acl_id", json!("acl-123")),
                ]),
            ),
            make_node(
                "tf_api",
                "API TF",
                "amazon-api-gateway",
                "service:networking-content-delivery:amazon-api-gateway",
                "aws_apigatewayv2_api",
                "api",
                meta(vec![("authorizer_type", json!("cognito"))]),
            ),
        ],
        LayoutOverrides::default(),
    );

    let sg = normalize_document_to_source_graph(
        &source,
        ArchitectureSourceKind::TerraformSource,
        "tf-alias",
        "2026-12-13T00:00:00Z",
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(sg.resources.len(), 2);

    let drift =
        compare_diagram_with_source(&diagram, &sg, SourceOfTruthPolicy::ManualApprovalMerge)
            .map_err(|e| e.to_string())?;
    assert_eq!(drift.in_sync_count, 2);
    assert!(
        drift.items.is_empty(),
        "Expected 0 drift on aliases: {:?}",
        drift.items
    );
    Ok(())
}

#[test]
fn u10_drift_detects_genai_edge_container_diffs_and_sync_preserves_layout_pins(
) -> Result<(), String> {
    let mut layout = LayoutOverrides::default();
    layout.nodes.insert(
        "cdn_web".to_string(),
        NodeLayoutOverride {
            x: Some(420.0),
            y: Some(180.0),
            w: Some(120.0),
            h: Some(80.0),
            pinned: true,
            label_position: None,
            layer_id: None,
        },
    );

    let diagram = wrap_doc(
        "u10-drift",
        4,
        vec![
            make_node(
                "bedrock_ai",
                "Bedrock LLM",
                "amazon-bedrock",
                "service:artificial-intelligence:amazon-bedrock",
                "aws_bedrock_inference_profile",
                "ai",
                meta(vec![
                    ("custom_note", json!("keep-me")),
                    ("guardrails_enabled", json!(false)),
                ]),
            ),
            make_node(
                "cdn_web",
                "Public Web CDN",
                "amazon-cloudfront",
                "service:networking-content-delivery:amazon-cloudfront",
                "aws_cloudfront_distribution",
                "cdn",
                meta(vec![("oac_enabled", json!(false))]),
            ),
            make_node(
                "api_main",
                "HTTP API",
                "amazon-api-gateway",
                "service:networking-content-delivery:amazon-api-gateway",
                "aws_apigatewayv2_api",
                "api",
                BTreeMap::new(),
            ),
            make_node(
                "eks_app",
                "EKS Cluster",
                "amazon-elastic-kubernetes-service",
                "service:containers:amazon-elastic-kubernetes-service",
                "aws_eks_cluster",
                "eks",
                meta(vec![("az_count", json!(1)), ("desired_count", json!(1))]),
            ),
            make_node(
                "legacy_worker",
                "Legacy Worker",
                "amazon-elastic-container-service",
                "service:containers:amazon-elastic-container-service",
                "aws_ecs_cluster",
                "legacy",
                BTreeMap::new(),
            ),
        ],
        layout,
    );

    let source = wrap_doc(
        "tf-source",
        0,
        vec![
            make_node(
                "tf_aws_bedrock_inference_profile_ai",
                "ai",
                "amazon-bedrock",
                "service:artificial-intelligence:amazon-bedrock",
                "aws_bedrock_inference_profile",
                "ai",
                meta(vec![
                    ("guardrail_id", json!("prod-guardrail")),
                    ("guardrails_enabled", json!(true)),
                    ("invocation_logging_enabled", json!(true)),
                    ("logging_destination", json!("/aws/bedrock/logs")),
                ]),
            ),
            make_node(
                "tf_aws_cloudfront_distribution_cdn",
                "cdn",
                "amazon-cloudfront",
                "service:networking-content-delivery:amazon-cloudfront",
                "aws_cloudfront_distribution",
                "cdn",
                meta(vec![
                    ("oac_enabled", json!(true)),
                    ("origin_access_control", json!("oac-main")),
                    ("waf_enabled", json!(true)),
                    (
                        "waf_web_acl_id",
                        json!("arn:aws:wafv2:us-east-1:123:global/webacl/edge/1"),
                    ),
                ]),
            ),
            make_node(
                "tf_aws_apigatewayv2_api_api",
                "api",
                "amazon-api-gateway",
                "service:networking-content-delivery:amazon-api-gateway",
                "aws_apigatewayv2_api",
                "api",
                meta(vec![
                    ("authorizer_type", json!("COGNITO")),
                    ("throttling_rate_limit", json!(50)),
                    ("throttling_burst_limit", json!(100)),
                ]),
            ),
            make_node(
                "tf_aws_eks_cluster_eks",
                "eks",
                "amazon-elastic-kubernetes-service",
                "service:containers:amazon-elastic-kubernetes-service",
                "aws_eks_cluster",
                "eks",
                meta(vec![
                    ("az_count", json!(2)),
                    ("desired_count", json!(3)),
                    ("subnet_ids", json!(["sub_a", "sub_b"])),
                ]),
            ),
        ],
        LayoutOverrides::default(),
    );

    let src_graph = normalize_document_to_source_graph(
        &source,
        ArchitectureSourceKind::TerraformSource,
        "tf-main",
        "2026-12-13T00:00:00Z",
    )
    .map_err(|e| e.to_string())?;
    let drift = compare_diagram_with_source(
        &diagram,
        &src_graph,
        SourceOfTruthPolicy::ManualApprovalMerge,
    )
    .map_err(|e| e.to_string())?;

    assert!(drift.requires_approval);
    assert_eq!(drift.stale_candidates, vec!["legacy_worker".to_string()]);

    let find_item = |elem: &str| {
        drift
            .items
            .iter()
            .find(|i| i.element_id == elem)
            .ok_or_else(|| format!("missing drift item {elem}"))
    };
    let bedrock_diff = find_item("bedrock_ai")?;
    assert_eq!(bedrock_diff.kind, DriftKind::Conflict);
    assert_eq!(bedrock_diff.severity, "high");
    assert!(bedrock_diff
        .field_diffs
        .iter()
        .any(|d| d.field == "guardrail_id"));
    assert!(bedrock_diff
        .field_diffs
        .iter()
        .any(|d| d.field == "invocation_logging_enabled"));

    let cdn_diff = find_item("cdn_web")?;
    assert_eq!(cdn_diff.severity, "high");
    assert!(cdn_diff
        .field_diffs
        .iter()
        .any(|d| d.field == "waf_web_acl_id"));
    assert!(cdn_diff
        .field_diffs
        .iter()
        .any(|d| d.field == "origin_access_control"));

    let api_diff = find_item("api_main")?;
    assert_eq!(api_diff.severity, "high");
    assert!(api_diff
        .field_diffs
        .iter()
        .any(|d| d.field == "authorizer_type"));
    assert!(api_diff
        .field_diffs
        .iter()
        .any(|d| d.field == "throttling_rate_limit"));

    let eks_diff = find_item("eks_app")?;
    assert_eq!(eks_diff.severity, "high");
    assert!(eks_diff.field_diffs.iter().any(|d| d.field == "az_count"));
    assert!(eks_diff
        .field_diffs
        .iter()
        .any(|d| d.field == "desired_count"));

    let proposal = propose_source_to_diagram_patch(&diagram, &source, &drift, PatchActor::User)
        .map_err(|e| e.to_string())?;
    assert_eq!(proposal.topology_patch.source.actor, PatchActor::User);
    assert!(proposal.requires_approval);
    assert!(proposal.layout_pins_preserved);
    assert_eq!(
        proposal.stale_candidates_preserved,
        vec!["legacy_worker".to_string()]
    );

    let outcome =
        apply_topology_patch(&diagram, &proposal.topology_patch).map_err(|e| e.to_string())?;
    let PatchApplyOutcome::Applied {
        document: updated, ..
    } = outcome
    else {
        return Err("Expected PatchApplyOutcome::Applied".to_string());
    };

    let updated_nodes = &updated.pages[0].topology.nodes;
    let bedrock = updated_nodes
        .iter()
        .find(|n| n.id == "bedrock_ai")
        .ok_or("missing bedrock_ai")?;
    assert_eq!(bedrock.metadata.get("custom_note"), Some(&json!("keep-me")));
    assert_eq!(
        bedrock.metadata.get("guardrail_id"),
        Some(&json!("prod-guardrail"))
    );
    assert_eq!(
        bedrock.metadata.get("invocation_logging_enabled"),
        Some(&json!(true))
    );

    let cdn = updated_nodes
        .iter()
        .find(|n| n.id == "cdn_web")
        .ok_or("missing cdn_web")?;
    assert_eq!(cdn.label, "Public Web CDN");
    assert_eq!(cdn.metadata.get("oac_enabled"), Some(&json!(true)));
    assert_eq!(
        cdn.metadata.get("origin_access_control"),
        Some(&json!("oac-main"))
    );

    let eks = updated_nodes
        .iter()
        .find(|n| n.id == "eks_app")
        .ok_or("missing eks_app")?;
    assert_eq!(eks.metadata.get("az_count"), Some(&json!(2)));
    assert_eq!(eks.metadata.get("desired_count"), Some(&json!(3)));

    assert!(
        updated_nodes.iter().any(|n| n.id == "legacy_worker"),
        "Stale candidate must NEVER be auto-deleted"
    );

    let pin = updated.pages[0]
        .layout_overrides
        .nodes
        .get("cdn_web")
        .ok_or("layout override missing")?;
    assert_eq!(pin.x, Some(420.0));
    assert_eq!(pin.y, Some(180.0));
    assert!(pin.pinned);
    Ok(())
}

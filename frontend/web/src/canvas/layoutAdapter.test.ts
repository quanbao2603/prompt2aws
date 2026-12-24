import { MarkerType } from "@xyflow/react";
import { describe, expect, it } from "vitest";

import type { ArchitectureDocument, CatalogMetadataResponse, LayoutResult } from "../api/types";
import {
  buildBatchDeleteElementsTopologyPatch,
  buildBatchPinLayoutPatch,
  buildConnectNodesTopologyPatch,
  buildDeleteElementTopologyPatch,
  buildPinContainerLayoutPatch,
  buildPinNodeLayoutPatch,
  buildReverseEdgeTopologyPatch,
  buildRoundedOrthogonalSvgPath,
  buildServiceMetadataIndex,
  buildUnpinLayoutPatch,
  buildUpdateEdgeTopologyPatch,
  buildUpdateNodeTopologyPatch,
  computeArrowTransform,
  computeDirectionalPosition,
  computeRustEdgeLabelCenter,
  findReverseDuplicateEdge,
  layoutResultToReactFlow,
  lookupServiceDescription,
  normalizeOrthogonalPoints,
  resolveContainerGroupAsset
} from "./layoutAdapter";

const SAMPLE_DOC: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "doc_test", title: "Test Arch" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: {
        containers: [
          { id: "subnet_pub", kind: "public_subnet", label: "Public Subnet", parent: "vpc_1" },
          { id: "vpc_1", kind: "vpc", label: "Main VPC", parent: "aws_cloud" },
          { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        ],
        nodes: [
          {
            id: "alb",
            kind: "aws_service",
            label: "Application LB",
            parent: "subnet_pub",
            catalog_ref: { slug: "elb_application_load_balancer" }
          },
          {
            id: "ecs",
            kind: "aws_service",
            label: "ECS Service",
            parent: "vpc_1",
            catalog_ref: { slug: "ecs" }
          }
        ],
        edges: [{ id: "e_1", from: "alb", to: "ecs", label: "HTTPS 443", relation: "sync" }]
      },
      layout_overrides: {
        nodes: {
          alb: { x: 140, y: 200, pinned: true },
          ecs: { x: 420, y: 200, pinned: false }
        }
      }
    }
  ]
};

const SAMPLE_LAYOUT: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 900, h: 600 },
  topology_fingerprint: "sha256:topo123",
  full_fingerprint: "sha256:full456",
  containers: {
    subnet_pub: {
      outer_rect: { x: 100, y: 150, w: 260, h: 180 },
      header_rect: { x: 100, y: 150, w: 260, h: 28 },
      content_rect: { x: 112, y: 186, w: 236, h: 132 }
    },
    vpc_1: {
      outer_rect: { x: 60, y: 90, w: 600, h: 360 },
      header_rect: { x: 60, y: 90, w: 600, h: 28 },
      content_rect: { x: 72, y: 126, w: 576, h: 312 }
    },
    aws_cloud: {
      outer_rect: { x: 20, y: 20, w: 720, h: 480 },
      header_rect: { x: 20, y: 20, w: 720, h: 30 },
      content_rect: { x: 32, y: 58, w: 696, h: 430 }
    }
  },
  nodes: {
    alb: {
      body_rect: { x: 140, y: 200, w: 110, h: 76 },
      label_rect: { x: 140, y: 280, w: 110, h: 24 },
      label_lines: ["Application LB"]
    },
    ecs: {
      body_rect: { x: 420, y: 200, w: 110, h: 76 },
      label_rect: { x: 420, y: 280, w: 110, h: 24 },
      label_lines: ["ECS Service"]
    }
  },
  edges: {
    e_1: {
      points: [
        { x: 250, y: 238 },
        { x: 335, y: 238 },
        { x: 335, y: 238 },
        { x: 420, y: 238 }
      ],
      label_rect: { x: 300, y: 218, w: 70, h: 18 }
    }
  }
};

const SAMPLE_METADATA: CatalogMetadataResponse = {
  api_version: "1",
  container_allowed_parents: {
    aws_cloud: [],
    vpc: ["aws_cloud", "region"]
  },
  services: [
    {
      entry_id: "service:compute:aws-lambda",
      slug: "aws-lambda",
      name: "AWS Lambda",
      scope: "Regional",
      short_label: "Lambda",
      description: "Serverless compute for event-driven functions.",
      semantic_tags: ["compute", "serverless"]
    },
    {
      entry_id: "service:storage:amazon-simple-storage-service",
      slug: "amazon-simple-storage-service",
      name: "Amazon S3",
      scope: "Regional",
      short_label: "S3",
      description: "Object storage built for durability and static hosting.",
      semantic_tags: ["storage"]
    }
  ],
  quick_connect_slugs: ["aws-lambda", "amazon-simple-storage-service"],
  builtin_containers: [
    {
      id: "group:aws-cloud-logo",
      kind: "aws_cloud",
      name: "AWS Cloud",
      slug: "aws-cloud-logo",
      asset: "icons/groups/aws-cloud-logo_dark.svg",
      asset_dark: "icons/groups/aws-cloud-logo.svg"
    }
  ]
};

describe("layoutAdapter pure Rust-to-ReactFlow invariants", () => {
  it("preserves exact Rust coordinates, dimensions, and orthogonal waypoints without JS re-layout", () => {
    const { nodes, edges } = layoutResultToReactFlow(SAMPLE_DOC, SAMPLE_LAYOUT, {
      bottleneckNodeIds: new Set(["ecs"]),
      builtinContainers: SAMPLE_METADATA.builtin_containers
    });

    const ids = nodes.map((n) => n.id);
    expect(ids.slice(0, 3)).toEqual(["aws_cloud", "vpc_1", "subnet_pub"]);
    expect(ids.slice(3)).toEqual(["alb", "ecs"]);

    const alb = nodes.find((n) => n.id === "alb");
    expect(alb?.position).toEqual({ x: 140, y: 200 });
    expect(alb?.width).toBe(110);
    expect(alb?.height).toBe(76);
    expect(alb?.data).toMatchObject({ pinned: true, bottleneck: false });

    const ecs = nodes.find((n) => n.id === "ecs");
    expect(ecs?.position).toEqual({ x: 420, y: 200 });
    expect(ecs?.data).toMatchObject({ pinned: false, bottleneck: true });

    expect(edges).toHaveLength(1);
    expect(edges[0].type).toBe("orthogonalRust");
    expect(edges[0].data).toMatchObject({
      points: SAMPLE_LAYOUT.edges.e_1.points,
      labelRect: SAMPLE_LAYOUT.edges.e_1.label_rect,
      label: "HTTPS 443"
    });
  });

  it("returns empty arrays when layout is null", () => {
    expect(layoutResultToReactFlow(null, null)).toEqual({ nodes: [], edges: [] });
  });

  it("pins ONLY explicitly dragged elements with ZERO implicit full-diagram anchors", () => {
    const batch = buildBatchPinLayoutPatch(
      "page_main",
      2,
      "sha256:full",
      [{ type: "node", id: "alb", x: 145.6, y: 209.4 }],
      "drag-1"
    );
    expect(batch.patch.patch_kind).toBe("layout");
    expect(batch.patch.operations).toHaveLength(1);
    expect(batch.patch.operations[0]).toEqual({
      op: "pin_node",
      id: "alb",
      position: { x: 146, y: 209 }
    });

    const pinNode = buildPinNodeLayoutPatch("page_main", 2, "sha256:full", "alb", 145.6, 209.4, "r1");
    expect(pinNode.patch.operations).toEqual([
      { op: "pin_node", id: "alb", position: { x: 146, y: 209 } }
    ]);

    const pinCont = buildPinContainerLayoutPatch("page_main", 2, "sha256:full", "vpc_1", 50.2, 80.7, "r2");
    expect(pinCont.patch.operations).toEqual([
      { op: "pin_container", id: "vpc_1", position: { x: 50, y: 81 } }
    ]);

    const unpin = buildUnpinLayoutPatch("page_main", 3, "sha256:full", "node", "alb", "r3");
    expect(unpin.patch.operations).toEqual([{ op: "unpin_node", id: "alb" }]);
  });

  it("builds Rust-authoritative orthogonal SVG paths, exact arrowhead tangents, and labelRect centers", () => {
    const raw = [
      { x: 100, y: 100 },
      { x: 200, y: 100 },
      { x: 200, y: 100 }, // duplicate point stripped
      { x: 200, y: 220 },
      { x: 340, y: 220 }
    ];
    const norm = normalizeOrthogonalPoints(raw);
    expect(norm).toEqual([
      { x: 100, y: 100 },
      { x: 200, y: 100 },
      { x: 200, y: 220 },
      { x: 340, y: 220 }
    ]);

    const path = buildRoundedOrthogonalSvgPath(norm, { cornerRadius: 8, endPullback: 3 });
    expect(path.startsWith("M 100 100")).toBe(true);
    expect(path).toContain("Q 200 100");
    expect(path).toContain("Q 200 220");
    expect(path.endsWith("L 337 220")).toBe(true);

    const endArrow = computeArrowTransform(norm[2], norm[3]);
    expect(endArrow).toEqual({ x: 340, y: 220, angleDeg: 0 });
    const startArrow = computeArrowTransform(norm[1], norm[0]);
    expect(startArrow).toEqual({ x: 100, y: 100, angleDeg: 180 });

    const labelFromRustRect = computeRustEdgeLabelCenter(norm, { x: 240, y: 200, w: 60, h: 20 });
    expect(labelFromRustRect).toEqual({ x: 270, y: 210 });

    const labelFallback = computeRustEdgeLabelCenter(norm, undefined);
    expect(labelFallback.x).toBeGreaterThanOrEqual(100);
    expect(labelFallback.y).toBeGreaterThanOrEqual(100);
  });

  it("resolves descriptions and dark/light container icons from Rust catalog metadata", () => {
    const idx = buildServiceMetadataIndex(SAMPLE_METADATA);
    expect(lookupServiceDescription("aws-lambda", "Worker", idx)).toContain("Serverless compute");
    expect(lookupServiceDescription("amazon-simple-storage-service", "Logs", idx)).toContain(
      "Object storage"
    );
    expect(lookupServiceDescription("unknown_slug", "Custom", idx)).toContain("Custom");
    expect(resolveContainerGroupAsset("aws_cloud", SAMPLE_METADATA.builtin_containers, false)).toBe(
      "icons/groups/aws-cloud-logo_dark.svg"
    );
    expect(resolveContainerGroupAsset("aws_cloud", SAMPLE_METADATA.builtin_containers, true)).toBe(
      "icons/groups/aws-cloud-logo.svg"
    );
  });

  it("builds update, connect, directional quick-connect position, and cascade-safe batch delete patches", () => {
    const upd = buildUpdateNodeTopologyPatch(
      "page_main",
      1,
      "sha256:topo123",
      "alb",
      { label: "Public ALB", subtitle: "HTTPS" },
      "req-upd"
    );
    expect(upd.patch.operations[0]).toEqual({
      op: "update_node",
      id: "alb",
      changes: { label: "Public ALB", subtitle: "HTTPS" }
    });

    const del = buildDeleteElementTopologyPatch(
      "page_main",
      1,
      "sha256:topo123",
      "container",
      "subnet_pub",
      true,
      "req-del"
    );
    expect(del.patch.operations[0]).toEqual({
      op: "delete_container",
      id: "subnet_pub",
      cascade: true
    });

    // Deleting vpc_1 + child subnet_pub + child node alb collapses to single cascade delete of vpc_1.
    const batchDel = buildBatchDeleteElementsTopologyPatch(
      "page_main",
      1,
      "sha256:topo123",
      [
        { type: "container", id: "vpc_1" },
        { type: "container", id: "subnet_pub" },
        { type: "node", id: "alb" }
      ],
      SAMPLE_DOC.pages[0].topology.containers,
      SAMPLE_DOC.pages[0].topology.nodes,
      SAMPLE_DOC.pages[0].topology.edges,
      true,
      "req-bdel"
    );
    expect(batchDel.patch.operations).toEqual([
      { op: "delete_container", id: "vpc_1", cascade: true }
    ]);

    const conn = buildConnectNodesTopologyPatch(
      "page_main",
      5,
      "sha256:topo123",
      "alb",
      "rds",
      new Set(["edge_alb_rds"]),
      "req-conn"
    );
    expect(conn.newEdgeId).toBe("edge_alb_rds_2");
    expect(conn.payload.patch.operations).toEqual([
      {
        op: "add_edge",
        edge: { id: "edge_alb_rds_2", from: "alb", to: "rds", direction: "one_way" }
      }
    ]);

    const rightPos = computeDirectionalPosition({ x: 100, y: 200, w: 72, h: 64 }, "right");
    expect(rightPos.x).toBeGreaterThan(250);
    expect(rightPos.y).toBe(200);
    const topPos = computeDirectionalPosition({ x: 100, y: 200, w: 72, h: 64 }, "top");
    expect(topPos.x).toBe(100);
    expect(topPos.y).toBeLessThan(100);
  });

  it("attaches previewStatus badges and animated flag when previewDiff sets are passed", () => {
    const { nodes, edges } = layoutResultToReactFlow(SAMPLE_DOC, SAMPLE_LAYOUT, {
      previewDiff: {
        addedContainers: new Set(["subnet_pub"]),
        updatedContainers: new Set(["vpc_1"]),
        addedNodes: new Set(["alb"]),
        deletedNodes: new Set(["ecs"]),
        addedEdges: new Set(["e_1"])
      }
    });

    expect(nodes.find((n) => n.id === "aws_cloud")?.data).toMatchObject({ previewStatus: null });
    expect(nodes.find((n) => n.id === "vpc_1")?.data).toMatchObject({ previewStatus: "updated" });
    expect(nodes.find((n) => n.id === "subnet_pub")?.data).toMatchObject({ previewStatus: "added" });
    expect(nodes.find((n) => n.id === "alb")?.data).toMatchObject({ previewStatus: "added" });
    expect(nodes.find((n) => n.id === "ecs")?.data).toMatchObject({ previewStatus: "deleted" });

    expect(edges[0].animated).toBe(true);
    expect(edges[0].data).toMatchObject({ previewStatus: "added" });
  });

  it("prefers live iconAssetBySlug over hallucinated catalog_ref.asset and resolves via entry_id tail or label", () => {
    const doc: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 1,
      meta: { id: "doc_icons", title: "Icon Priority Test" },
      pages: [
        {
          id: "page_main",
          name: "Main",
          topology: {
            containers: [],
            nodes: [
              {
                id: "n_amplify",
                kind: "aws_service",
                label: "AWS Amplify",
                catalog_ref: {
                  entry_id: "service:front-end-web-mobile:aws-amplify",
                  slug: "aws-amplify",
                  asset: "icons/services/wrong-category/hallucinated-amplify.svg"
                }
              },
              {
                id: "n_neptune",
                kind: "aws_service",
                label: "Amazon Neptune",
                catalog_ref: {
                  entry_id: "service:stale-category:amazon-neptune",
                  slug: "neptune_stale",
                  asset: "icons/services/wrong/neptune.svg"
                }
              },
              {
                id: "n_users",
                kind: "actor",
                label: "Users",
                catalog_ref: {
                  slug: "unknown_actor_slug",
                  asset: "icons/hallucinated/users.svg"
                }
              },
              {
                id: "n_fallback",
                kind: "aws_service",
                label: "Custom Internal Service",
                catalog_ref: {
                  slug: "custom_unlisted",
                  asset: "icons/custom/fallback.svg"
                }
              }
            ],
            edges: []
          }
        }
      ]
    };

    const layout: LayoutResult = {
      page_id: "page_main",
      bounds: { x: 0, y: 0, w: 600, h: 200 },
      topology_fingerprint: "sha256:t",
      full_fingerprint: "sha256:f",
      containers: {},
      nodes: {
        n_amplify: {
          body_rect: { x: 20, y: 20, w: 64, h: 64 },
          label_rect: { x: 20, y: 88, w: 64, h: 16 },
          label_lines: ["AWS Amplify"]
        },
        n_neptune: {
          body_rect: { x: 140, y: 20, w: 64, h: 64 },
          label_rect: { x: 140, y: 88, w: 64, h: 16 },
          label_lines: ["Amazon Neptune"]
        },
        n_users: {
          body_rect: { x: 260, y: 20, w: 64, h: 64 },
          label_rect: { x: 260, y: 88, w: 64, h: 16 },
          label_lines: ["Users"]
        },
        n_fallback: {
          body_rect: { x: 380, y: 20, w: 64, h: 64 },
          label_rect: { x: 380, y: 88, w: 64, h: 16 },
          label_lines: ["Custom Internal Service"]
        }
      },
      edges: {}
    };

    const { nodes } = layoutResultToReactFlow(doc, layout, {
      iconAssetBySlug: {
        "service:front-end-web-mobile:aws-amplify":
          "icons/services/front-end-web-mobile/aws-amplify.svg",
        "amazon-neptune": "icons/services/database/amazon-neptune.svg",
        users: "icons/resources/general-icons/users.svg"
      }
    });

    expect(nodes.find((n) => n.id === "n_amplify")?.data).toMatchObject({
      iconAsset: "icons/services/front-end-web-mobile/aws-amplify.svg"
    });
    expect(nodes.find((n) => n.id === "n_neptune")?.data).toMatchObject({
      iconAsset: "icons/services/database/amazon-neptune.svg"
    });
    expect(nodes.find((n) => n.id === "n_users")?.data).toMatchObject({
      iconAsset: "icons/resources/general-icons/users.svg"
    });
    expect(nodes.find((n) => n.id === "n_fallback")?.data).toMatchObject({
      iconAsset: "icons/custom/fallback.svg"
    });
  });

  it("emits markerStart and markerEnd for bidirectional edges, markerEnd only for one_way, and neither for none", () => {
    const doc: ArchitectureDocument = {
      ...SAMPLE_DOC,
      pages: [
        {
          ...SAMPLE_DOC.pages[0],
          topology: {
            ...SAMPLE_DOC.pages[0].topology,
            edges: [
              { id: "e_bi", from: "alb", to: "ecs", direction: "bidirectional", label: "Sync" },
              { id: "e_one", from: "alb", to: "ecs", direction: "one_way" },
              { id: "e_none", from: "alb", to: "ecs", direction: "none" }
            ]
          }
        }
      ]
    };

    const route = SAMPLE_LAYOUT.edges.e_1;
    const layout: LayoutResult = {
      ...SAMPLE_LAYOUT,
      edges: { e_bi: route, e_one: route, e_none: route }
    };

    const { edges } = layoutResultToReactFlow(doc, layout);
    const bi = edges.find((e) => e.id === "e_bi");
    const one = edges.find((e) => e.id === "e_one");
    const none = edges.find((e) => e.id === "e_none");

    expect(bi?.markerStart).toEqual({ type: MarkerType.ArrowClosed });
    expect(bi?.markerEnd).toEqual({ type: MarkerType.ArrowClosed });
    expect(bi?.data).toMatchObject({ direction: "bidirectional" });

    expect(one?.markerStart).toBeUndefined();
    expect(one?.markerEnd).toEqual({ type: MarkerType.ArrowClosed });

    expect(none?.markerStart).toBeUndefined();
    expect(none?.markerEnd).toBeUndefined();
  });

  it("builds update_edge and reverse_edge TopologyPatches matching EdgeChanges schema and detects APP_DUPLICATE_EDGE conflicts (WL-3)", () => {
    const upd = buildUpdateEdgeTopologyPatch("page_2", 7, "sha256:fp7", "e_1", {
      label: "gRPC",
      direction: "bidirectional",
      relation: "event_trigger",
      style: { dashed: true, animated: true, emphasis: "primary" }
    });
    expect(upd.expected_document_revision).toBe(7);
    expect(upd.patch.target_page_id).toBe("page_2");
    expect(upd.patch.base_topology_fingerprint).toBe("sha256:fp7");
    expect(upd.patch.operations).toEqual([
      {
        op: "update_edge",
        id: "e_1",
        changes: {
          label: "gRPC",
          direction: "bidirectional",
          relation: "event_trigger",
          style: { dashed: true, animated: true, emphasis: "primary" }
        }
      }
    ]);

    const rev = buildReverseEdgeTopologyPatch("page_2", 8, "sha256:fp8", {
      id: "e_1",
      from: "alb",
      to: "ecs"
    });
    expect(rev.patch.operations).toEqual([
      { op: "update_edge", id: "e_1", changes: { from: "ecs", to: "alb" } }
    ]);

    // Duplicate detection respects normalized relation (allows parallel edges with distinct relations).
    const edges = [
      { id: "e_1", from: "alb", to: "ecs", relation: "traffic" },
      { id: "e_2", from: "ecs", to: "alb", relation: "traffic" },
      { id: "e_3", from: "ecs", to: "alb", relation: "monitoring" }
    ];
    expect(findReverseDuplicateEdge(edges, { id: "e_1", from: "alb", to: "ecs", relation: "traffic" })?.id).toBe("e_2");
    expect(findReverseDuplicateEdge(edges, { id: "e_1", from: "alb", to: "ecs", relation: "auth" })).toBeNull();
  });

  it("projects EdgeSemanticStyle { dashed, animated } onto OrthogonalRustEdgeData and RfEdge.animated (WL-3)", () => {
    const doc: ArchitectureDocument = {
      ...SAMPLE_DOC,
      pages: [
        {
          ...SAMPLE_DOC.pages[0],
          topology: {
            ...SAMPLE_DOC.pages[0].topology,
            edges: [
              {
                id: "e_1",
                from: "alb",
                to: "ecs",
                direction: "one_way",
                relation: "traffic",
                style: { dashed: true, animated: true, emphasis: "primary" }
              }
            ]
          }
        }
      ]
    };
    const { edges } = layoutResultToReactFlow(doc, SAMPLE_LAYOUT);
    expect(edges[0]?.animated).toBe(true);
    expect(edges[0]?.data).toMatchObject({
      style: { dashed: true, animated: true, emphasis: "primary" }
    });
  });
});

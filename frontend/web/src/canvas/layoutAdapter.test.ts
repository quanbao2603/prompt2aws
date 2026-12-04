import { MarkerType } from "@xyflow/react";
import { describe, expect, it } from "vitest";

import type { ArchitectureDocument, CatalogIconEntry, LayoutResult } from "../api/types";
import { getAwsServiceDescription } from "./awsServiceInfo";
import {
  buildAddCatalogNodeTopologyPatch,
  buildAddContainerTopologyPatch,
  buildAdoptContainedNodesTopologyPatch,
  buildConnectNodesTopologyPatch,
  buildDeleteElementTopologyPatch,
  buildPinContainerLayoutPatch,
  buildPinNodeLayoutPatch,
  buildQuickConnectTopologyPatch,
  buildUnpinLayoutPatch,
  buildUpdateNodeTopologyPatch,
  collectUnpinnedLayoutAnchors,
  computeDirectionalPosition,
  computeSmartEdgeRoute,
  expandPinBatchWithAnchors,
  findVisuallyContainedNodes,
  layoutResultToReactFlow,
  planVisualHierarchySync,
  resolveValidParentForContainer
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
        edges: [
          { id: "e_1", from: "alb", to: "ecs", label: "HTTPS 443", relation: "sync" }
        ]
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

describe("layoutAdapter pure Rust-to-ReactFlow invariants", () => {
  it("preserves exact Rust coordinates, dimensions, and orthogonal waypoints without JS re-layout", () => {
    const { nodes, edges } = layoutResultToReactFlow(SAMPLE_DOC, SAMPLE_LAYOUT, {
      bottleneckNodeIds: new Set(["ecs"])
    });

    // Containers sorted shallowest -> deepest before service nodes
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
      label: "HTTPS 443"
    });
  });

  it("returns empty arrays when layout is null", () => {
    expect(layoutResultToReactFlow(null, null)).toEqual({ nodes: [], edges: [] });
  });

  it("builds pin/unpin LayoutPatch payloads without mutating topology fields", () => {
    const pinNode = buildPinNodeLayoutPatch("page_main", 2, "sha256:full", "alb", 145.6, 209.4, "r1");
    expect(pinNode.patch.patch_kind).toBe("layout");
    expect(pinNode.patch.operations[0]).toEqual({
      op: "pin_node",
      id: "alb",
      position: { x: 146, y: 209 }
    });

    const pinCont = buildPinContainerLayoutPatch("page_main", 2, "sha256:full", "vpc_1", 50.2, 80.7, "r2");
    expect(pinCont.patch.operations[0]).toEqual({
      op: "pin_container",
      id: "vpc_1",
      position: { x: 50, y: 81 }
    });

    const unpin = buildUnpinLayoutPatch("page_main", 3, "sha256:full", "node", "alb", "r3");
    expect(unpin.patch.operations[0]).toEqual({ op: "unpin_node", id: "alb" });
  });

  it("builds unique add_node TopologyPatch avoiding ID collisions and preserving parent", () => {
    const entry: CatalogIconEntry = {
      id: "aws:service:lambda",
      kind: "service",
      name: "AWS Lambda",
      slug: "lambda",
      asset: "icons/lambda.svg"
    };
    const patch = buildAddCatalogNodeTopologyPatch(
      "page_main",
      1,
      "sha256:topo123",
      entry,
      new Set(["lambda_1"]),
      "vpc_1",
      "req-add"
    );
    expect(patch.patch.patch_kind).toBe("topology");
    expect(patch.patch.operations[0]).toEqual({
      op: "add_node",
      node: {
        id: "lambda_2",
        kind: "service",
        label: "AWS Lambda",
        parent: "vpc_1",
        catalog_ref: {
          catalog_id: "aws-icons",
          entry_id: "aws:service:lambda",
          kind: "service",
          slug: "lambda",
          asset: "icons/lambda.svg"
        }
      }
    });
  });

  it("builds add_container TopologyPatch and resolves valid AWS hierarchy parents", () => {
    const containers = [
      { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" },
      { id: "vpc_1", kind: "vpc", label: "VPC", parent: "aws_cloud" }
    ];
    const resolved = resolveValidParentForContainer("private_subnet", containers, "aws_cloud");
    expect(resolved.error).toBeUndefined();
    expect(resolved.parentId).toBe("vpc_1");

    const built = buildAddContainerTopologyPatch(
      "page_main",
      2,
      "sha256:topo123",
      {
        id: "group:private-subnet",
        kind: "group",
        name: "Private Subnet",
        slug: "private-subnet",
        asset: "icons/groups/private-subnet.svg"
      },
      new Set(["aws_cloud", "vpc_1"]),
      resolved.parentId,
      "req-add-c"
    );
    expect(built.containerKind).toBe("private_subnet");
    expect(built.payload.patch.operations[0]).toEqual({
      op: "add_container",
      container: {
        id: "private_subnet_1",
        kind: "private_subnet",
        label: "Private Subnet",
        parent: "vpc_1"
      }
    });
  });

  it("builds update_node and cascade delete TopologyPatch payloads", () => {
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
  });

  it("builds atomic quick-connect add_node + add_edge patch, directional position, and AWS descriptions", () => {
    const built = buildQuickConnectTopologyPatch(
      "page_main",
      3,
      "sha256:topo123",
      "alb",
      {
        id: "service:storage:amazon-simple-storage-service",
        kind: "service",
        name: "Amazon S3",
        slug: "amazon-simple-storage-service",
        asset: "icons/services/storage/amazon-simple-storage-service.svg"
      },
      new Set(["alb"]),
      new Set(["e1"]),
      "subnet_pub",
      "req-qc"
    );
    expect(built.newNodeId).toBe("amazon_simple_storage_service_1");
    expect(built.payload.patch.operations).toHaveLength(2);
    expect(built.payload.patch.operations[1]).toEqual({
      op: "add_edge",
      edge: {
        id: built.newEdgeId,
        from: "alb",
        to: built.newNodeId,
        direction: "one_way"
      }
    });

    const rightPos = computeDirectionalPosition({ x: 100, y: 200, w: 72, h: 64 }, "right");
    expect(rightPos.x).toBeGreaterThan(250);
    expect(rightPos.y).toBe(200);
    const topPos = computeDirectionalPosition({ x: 100, y: 200, w: 72, h: 64 }, "top");
    expect(topPos.x).toBe(100);
    expect(topPos.y).toBeLessThan(100);

    expect(getAwsServiceDescription("amazon-simple-storage-service", "Access Logs")).toContain(
      "Object storage"
    );
    expect(getAwsServiceDescription("aws-lambda", "Worker")).toContain("Serverless compute");
  });

  it("smart-routes edges cleanly per OpenArchFlow geometry with service label clearance", () => {
    // Target to upper-right -> exits right, enters left perpendicularly.
    const toRight = computeSmartEdgeRoute(
      { x: 200, y: 200, w: 64, h: 64, isService: true },
      { x: 420, y: 120, w: 64, h: 64, isService: true }
    );
    expect(toRight.srcSide).toBe("right");
    expect(toRight.tgtSide).toBe("left");
    expect(toRight.srcX).toBe(268);
    expect(toRight.tgtX).toBe(416);

    // Target to lower-left with |dx| >= |dy| -> exits left, enters right (never grazes top edge).
    const toLowerLeft = computeSmartEdgeRoute(
      { x: 300, y: 200, w: 64, h: 64, isService: true },
      { x: 100, y: 340, w: 64, h: 64, isService: true }
    );
    expect(toLowerLeft.srcSide).toBe("left");
    expect(toLowerLeft.tgtSide).toBe("right");

    // Target directly below -> exits bottom BELOW the service label (+26px) and enters top center.
    const toBelow = computeSmartEdgeRoute(
      { x: 200, y: 100, w: 64, h: 64, isService: true },
      { x: 210, y: 300, w: 64, h: 64, isService: true }
    );
    expect(toBelow.srcSide).toBe("bottom");
    expect(toBelow.tgtSide).toBe("top");
    expect(toBelow.srcY).toBe(190); // 100 + 64 + 26 label clearance
    expect(toBelow.tgtY).toBe(296); // 300 - 4 gap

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

    const adoptions = findVisuallyContainedNodes(
      [{ id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }],
      [
        { id: "n_in", kind: "service", label: "Lambda" },
        { id: "n_out", kind: "service", label: "Users" }
      ],
      {
        page_id: "page_main",
        topology_fingerprint: "sha256:t",
        full_fingerprint: "sha256:f",
        bounds: { x: 0, y: 0, w: 600, h: 400 },
        containers: {
          aws_cloud: {
            outer_rect: { x: 100, y: 100, w: 400, h: 300 },
            header_rect: { x: 100, y: 100, w: 400, h: 28 },
            content_rect: { x: 112, y: 136, w: 376, h: 252 }
          }
        },
        nodes: {
          n_in: { body_rect: { x: 200, y: 200, w: 64, h: 64 }, label_rect: { x: 200, y: 268, w: 64, h: 16 }, label_lines: ["Lambda"] },
          n_out: { body_rect: { x: 10, y: 10, w: 64, h: 64 }, label_rect: { x: 10, y: 78, w: 64, h: 16 }, label_lines: ["Users"] }
        },
        edges: {}
      }
    );
    expect(adoptions).toEqual([{ nodeId: "n_in", containerId: "aws_cloud" }]);
    const adoptPatch = buildAdoptContainedNodesTopologyPatch("page_main", 5, "sha256:topo", adoptions, "req-ad");
    expect(adoptPatch.patch.operations).toEqual([
      { op: "move_node_parent", id: "n_in", parent: "aws_cloud" }
    ]);

    // Existing node already inside aws_cloud dragged into nested Custom Component Group ->
    // planVisualHierarchySync adopts BOTH the nested container into aws_cloud AND the node into the inner container!
    const nestedPlan = planVisualHierarchySync(
      [
        { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" },
        { id: "web_ui", kind: "component_group", label: "Web UI component" }
      ],
      [{ id: "amplify", kind: "service", label: "AWS Amplify", parent: "aws_cloud" }],
      {
        page_id: "page_main",
        topology_fingerprint: "sha256:t",
        full_fingerprint: "sha256:f",
        bounds: { x: 0, y: 0, w: 900, h: 600 },
        containers: {
          aws_cloud: {
            outer_rect: { x: 40, y: 40, w: 800, h: 500 },
            header_rect: { x: 40, y: 40, w: 800, h: 28 },
            content_rect: { x: 52, y: 76, w: 776, h: 452 }
          },
          web_ui: {
            outer_rect: { x: 100, y: 120, w: 300, h: 220 },
            header_rect: { x: 100, y: 120, w: 300, h: 28 },
            content_rect: { x: 112, y: 156, w: 276, h: 172 }
          }
        },
        nodes: {
          amplify: {
            body_rect: { x: 180, y: 190, w: 64, h: 64 },
            label_rect: { x: 180, y: 258, w: 64, h: 16 },
            label_lines: ["AWS Amplify"]
          }
        },
        edges: {}
      }
    );
    expect(nestedPlan.containerMoves).toEqual([{ containerId: "web_ui", parent: "aws_cloud" }]);
    expect(nestedPlan.nodeMoves).toEqual([
      { nodeId: "amplify", candidates: ["web_ui", "aws_cloud", null] }
    ]);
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

  it("collectUnpinnedLayoutAnchors anchors unpinned containers (x,y,w,h) and nodes (x,y) while skipping pinned & excluded IDs", () => {
    const layout: LayoutResult = {
      ...SAMPLE_LAYOUT,
      containers: {
        aws_cloud: { ...SAMPLE_LAYOUT.containers.aws_cloud, pinned: false },
        vpc_1: { ...SAMPLE_LAYOUT.containers.vpc_1, pinned: true },
        subnet_pub: { ...SAMPLE_LAYOUT.containers.subnet_pub, pinned: false }
      },
      nodes: {
        alb: { ...SAMPLE_LAYOUT.nodes.alb, pinned: true },
        ecs: { ...SAMPLE_LAYOUT.nodes.ecs, pinned: false }
      }
    };

    const anchors = collectUnpinnedLayoutAnchors(layout, new Set(["subnet_pub"]));
    expect(anchors).toEqual([
      { type: "container", id: "aws_cloud", x: 20, y: 20, w: 720, h: 480 },
      { type: "node", id: "ecs", x: 420, y: 200 }
    ]);
    expect(collectUnpinnedLayoutAnchors(null, new Set())).toEqual([]);
  });

  it("expandPinBatchWithAnchors anchors unpinned aws_cloud on root node drag and translates pinned descendants on container drag", () => {
    const containers = [
      { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" },
      { id: "vpc_1", kind: "vpc", label: "Main VPC", parent: "aws_cloud" },
      { id: "subnet_pub", kind: "public_subnet", label: "Public Subnet", parent: "vpc_1" }
    ];
    const nodes = [
      { id: "alb", kind: "service", label: "ALB", parent: "subnet_pub" },
      { id: "ecs", kind: "service", label: "ECS", parent: "vpc_1" },
      { id: "s3_root", kind: "service", label: "S3" }
    ];
    const layout: LayoutResult = {
      ...SAMPLE_LAYOUT,
      containers: {
        aws_cloud: { ...SAMPLE_LAYOUT.containers.aws_cloud, pinned: false },
        vpc_1: { ...SAMPLE_LAYOUT.containers.vpc_1, pinned: true },
        subnet_pub: { ...SAMPLE_LAYOUT.containers.subnet_pub, pinned: false }
      },
      nodes: {
        alb: { ...SAMPLE_LAYOUT.nodes.alb, pinned: true },
        ecs: { ...SAMPLE_LAYOUT.nodes.ecs, pinned: false },
        s3_root: {
          body_rect: { x: 800, y: 100, w: 64, h: 64 },
          label_rect: { x: 800, y: 168, w: 64, h: 16 },
          label_lines: ["S3"],
          pinned: false
        }
      }
    };

    // 1. Dragging root s3_root into unpinned aws_cloud anchors aws_cloud, subnet_pub, and ecs.
    const rootDrag = expandPinBatchWithAnchors(
      [{ type: "node", id: "s3_root", x: 200, y: 200 }],
      containers,
      nodes,
      layout
    );
    expect(rootDrag).toEqual([
      { type: "node", id: "s3_root", x: 200, y: 200 },
      { type: "container", id: "aws_cloud", x: 20, y: 20, w: 720, h: 480 },
      { type: "container", id: "subnet_pub", x: 100, y: 150, w: 260, h: 180 },
      { type: "node", id: "ecs", x: 420, y: 200 }
    ]);

    // 2. Dragging aws_cloud by (+50, +30) excludes unpinned descendants (subnet_pub, ecs),
    // translates already-pinned descendants (vpc_1, alb) by (+50, +30), and anchors unpinned root sibling s3_root.
    const containerDrag = expandPinBatchWithAnchors(
      [{ type: "container", id: "aws_cloud", x: 70, y: 50 }],
      containers,
      nodes,
      layout
    );
    expect(containerDrag).toEqual([
      { type: "container", id: "aws_cloud", x: 70, y: 50 },
      { type: "container", id: "vpc_1", x: 110, y: 120, w: 600, h: 360 },
      { type: "node", id: "alb", x: 190, y: 230 },
      { type: "node", id: "s3_root", x: 800, y: 100 }
    ]);
  });
});

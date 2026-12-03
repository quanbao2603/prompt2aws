import { describe, expect, it } from "vitest";

import type { ArchitectureDocument, CatalogIconEntry, LayoutResult } from "../api/types";
import {
  buildAddCatalogNodeTopologyPatch,
  buildAddContainerTopologyPatch,
  buildDeleteElementTopologyPatch,
  buildPinContainerLayoutPatch,
  buildPinNodeLayoutPatch,
  buildUnpinLayoutPatch,
  buildUpdateNodeTopologyPatch,
  layoutResultToReactFlow,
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
        nodes: { alb: { position: { x: 140, y: 200 } } }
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
});

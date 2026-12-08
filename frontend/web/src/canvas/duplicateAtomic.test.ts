import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiClientError, LocalCanvasApiClient } from "../api/client";
import type { ArchitectureDocument, ArchitecturePage, LayoutResult } from "../api/types";
import { captureClipboardSnapshot } from "./clipboardSnapshot";
import { execApplyEdgePatch, execDuplicateFromSnapshot } from "../hooks/canvasMutationActions";

const RICH_PAGE: ArchitecturePage = {
  id: "page_main",
  name: "Main",
  topology: {
    containers: [
      {
        id: "vpc_1",
        kind: "vpc",
        label: "Main VPC",
        iac: { resource_type: "aws_vpc", resource_name: "main_vpc" },
        aws_ref: { resource_id: "vpc-123", region: "us-east-1", source: "aws_discovery" }
      }
    ],
    nodes: [
      {
        id: "api_gw",
        kind: "service",
        label: "API GW",
        parent: "vpc_1",
        catalog_ref: { slug: "api_gateway", entry_id: "aws:api_gateway" },
        iac: { resource_type: "aws_apigatewayv2_api", resource_name: "public_api" },
        pricing: { region: "us-east-1", sku: "HTTP_API", unit: "million", quantity: 10 },
        simulation: { enabled: true, latency_ms: 15 },
        aws_ref: { arn: "arn:aws:apigateway:us-east-1::/apis/1", source: "ministack" },
        custom_data: { tier: "gold" }
      },
      {
        id: "lambda_fn",
        kind: "service",
        label: "Worker",
        parent: "vpc_1"
      }
    ],
    edges: [
      {
        id: "e_1",
        from: "api_gw",
        to: "lambda_fn",
        label: "Invoke",
        description: "Signed IAM invoke",
        direction: "one_way",
        relation: "event_trigger",
        iac_dependency: true,
        simulation_action: { action_type: "trigger", query: "sync=true" }
      },
      {
        id: "e_2",
        from: "lambda_fn",
        to: "api_gw",
        label: "Invoke",
        direction: "one_way",
        relation: "event_trigger"
      }
    ]
  }
};

const RICH_LAYOUT: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "sha256:t1",
  full_fingerprint: "sha256:f1",
  containers: {
    vpc_1: {
      outer_rect: { x: 20, y: 20, w: 400, h: 300 },
      header_rect: { x: 20, y: 20, w: 400, h: 32 },
      content_rect: { x: 30, y: 60, w: 380, h: 250 }
    }
  },
  nodes: {
    api_gw: {
      body_rect: { x: 60, y: 100, w: 64, h: 64 },
      label_rect: { x: 50, y: 170, w: 84, h: 16 },
      label_lines: ["API GW"]
    },
    lambda_fn: {
      body_rect: { x: 220, y: 100, w: 64, h: 64 },
      label_rect: { x: 210, y: 170, w: 84, h: 16 },
      label_lines: ["Worker"]
    }
  },
  edges: {}
};

const RICH_DOC: ArchitectureDocument = {
  schema_version: 1,
  document_revision: 1,
  meta: { id: "doc_b1", title: "B1" },
  pages: [RICH_PAGE, { id: "page_2", name: "Page 2", topology: { containers: [], nodes: [], edges: [] } }]
};

afterEach(() => {
  delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  vi.restoreAllMocks();
});

describe("F-R17-05 Atomic Duplicate/Paste & Semantic Fidelity", () => {
  it("captureClipboardSnapshot deep-clones all canonical node/container/edge slots", () => {
    const snap = captureClipboardSnapshot(new Set(["vpc_1", "api_gw", "lambda_fn"]), RICH_PAGE, RICH_LAYOUT);
    expect(snap).not.toBeNull();
    expect(snap!.containers[0].container.iac).toEqual({ resource_type: "aws_vpc", resource_name: "main_vpc" });
    expect(snap!.containers[0].container.aws_ref?.resource_id).toBe("vpc-123");
    expect(snap!.nodes[0].node.iac?.resource_name).toBe("public_api");
    expect(snap!.nodes[0].node.pricing?.sku).toBe("HTTP_API");
    expect(snap!.nodes[0].node.simulation?.latency_ms).toBe(15);
    expect(snap!.nodes[0].node.aws_ref?.source).toBe("ministack");
    expect(snap!.nodes[0].node.custom_data).toEqual({ tier: "gold" });
    expect(snap!.edges[0].description).toBe("Signed IAM invoke");

    // Mutating snapshot does not mutate source page
    snap!.nodes[0].node.custom_data!.tier = "silver";
    expect(RICH_PAGE.topology.nodes[0].custom_data?.tier).toBe("gold");
  });

  it("execDuplicateFromSnapshot uses ONE atomic duplicateElementsAtomic call, preserves pins, and surfaces fidelity_warnings", async () => {
    const snap = captureClipboardSnapshot(new Set(["api_gw", "lambda_fn"]), RICH_PAGE, RICH_LAYOUT)!;
    const duplicateElementsAtomic = vi.fn().mockResolvedValue({
      document: RICH_DOC,
      summary: { id: "doc_b1", title: "B1", document_revision: 2, topology_fingerprint: "sha256:t2", full_fingerprint: "sha256:f2" },
      version: { version_id: "v2", document_revision: 2, actor: "canvas-user", summary: "Dup", created_at_epoch_secs: 1700000002 },
      validation: { issues: [] },
      topology_fingerprint: "sha256:t2",
      full_fingerprint: "sha256:f2",
      layouts: [RICH_LAYOUT],
      duplicated_ids: [{ type: "node", id: "api_gw_copy" }, { type: "node", id: "lambda_fn_copy" }],
      duplicated_edge_ids: ["e_1_copy"],
      id_map: { api_gw: "api_gw_copy", lambda_fn: "lambda_fn_copy" },
      fidelity_warnings: ["cleared missing parent 'vpc_1' on node 'api_gw' -> 'api_gw_copy'"]
    });
    const applyTopologyPatch = vi.fn();
    const applyLayoutPatch = vi.fn();

    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "tok");
    client.duplicateElementsAtomic = duplicateElementsAtomic;
    client.applyTopologyPatch = applyTopologyPatch;
    client.applyLayoutPatch = applyLayoutPatch;

    const showInfo = vi.fn();
    await execDuplicateFromSnapshot(
      {
        api: client,
        commitDocState: vi.fn(),
        setSelected: vi.fn(),
        setDocuments: vi.fn(),
        setVersions: vi.fn(),
        refreshDocLists: vi.fn().mockResolvedValue(undefined),
        loadDocument: vi.fn().mockResolvedValue(undefined),
        showInfo,
        showError: vi.fn()
      },
      {
        docId: "doc_b1",
        revision: 1,
        topoFp: "sha256:t1",
        fullFp: "sha256:f1",
        pageId: "page_2",
        doc: RICH_DOC,
        layout: RICH_LAYOUT
      },
      snap,
      1,
      true
    );

    expect(duplicateElementsAtomic).toHaveBeenCalledTimes(1);
    expect(applyTopologyPatch).not.toHaveBeenCalled();
    expect(applyLayoutPatch).not.toHaveBeenCalled();

    const req = duplicateElementsAtomic.mock.calls[0][1];
    expect(req.target_page_id).toBe("page_2");
    expect(req.snapshot?.nodes[0].iac?.resource_name).toBe("public_api");
    expect(req.snapshot?.pin_positions).toEqual({
      api_gw: { x: 60, y: 100 },
      lambda_fn: { x: 220, y: 100 }
    });
    expect(showInfo.mock.calls[0][0]).toContain("cleared missing parent 'vpc_1'");
  });

  it("execApplyEdgePatch delegates duplicate edge detection to Rust (409 APP_DUPLICATE_EDGE)", async () => {
    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "tok");
    const applyTopologyPatch = vi.fn().mockRejectedValue(
      new ApiClientError(409, "APP_DUPLICATE_EDGE", "edge (api_gw -> lambda_fn) already exists")
    );
    client.applyTopologyPatch = applyTopologyPatch;

    await expect(
      execApplyEdgePatch(
        {
          api: client,
          commitDocState: vi.fn(),
          setSelected: vi.fn(),
          setDocuments: vi.fn(),
          setVersions: vi.fn(),
          refreshDocLists: vi.fn().mockResolvedValue(undefined),
          loadDocument: vi.fn().mockResolvedValue(undefined),
          showInfo: vi.fn(),
          showError: vi.fn()
        },
        {
          docId: "doc_b1",
          revision: 1,
          topoFp: "sha256:t1",
          fullFp: "sha256:f1",
          pageId: "page_main",
          doc: RICH_DOC,
          layout: RICH_LAYOUT
        },
        "e_2",
        (e) => ({ from: e.to, to: e.from }),
        "Reversed"
      )
    ).rejects.toMatchObject({ status: 409, code: "APP_DUPLICATE_EDGE" });

    // Must NOT pre-block in TS; must call Rust authoritative endpoint.
    expect(applyTopologyPatch).toHaveBeenCalledTimes(1);
  });

  it("TauriTransport dispatches POST /commands/duplicate to cmd_duplicate_elements_atomic", async () => {
    const invokeMock = vi.fn(async () => ({
      ipc_version: "v1",
      ok: true,
      network_state: "local-only",
      data: {
        api_version: "v1",
        document: RICH_DOC,
        summary: { id: "doc_b1", title: "B1", document_revision: 2, topology_fingerprint: "t2", full_fingerprint: "f2" },
        version: { version_id: "v2", document_revision: 2, actor: "canvas-user", summary: "Dup", created_at_epoch_secs: 1 },
        validation: { issues: [] },
        topology_fingerprint: "t2",
        full_fingerprint: "f2",
        layouts: [],
        duplicated_ids: [{ type: "node", id: "api_gw_copy" }],
        duplicated_edge_ids: [],
        id_map: { api_gw: "api_gw_copy" },
        fidelity_warnings: []
      }
    }));
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke: invokeMock };

    const client = new LocalCanvasApiClient();
    const res = await client.duplicateElementsAtomic("doc_b1", {
      expected_document_revision: 1,
      target_page_id: "page_main",
      selected_node_ids: ["api_gw"]
    });
    expect(res.summary.document_revision).toBe(2);
    expect(invokeMock).toHaveBeenCalledWith("cmd_duplicate_elements_atomic", {
      documentId: "doc_b1",
      request: expect.objectContaining({ expected_document_revision: 1, target_page_id: "page_main" })
    });
  });
});

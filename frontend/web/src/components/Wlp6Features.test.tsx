import React from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { LocalCanvasApiClient } from "../api/client";
import type { ArchitectureDocument, DiscoveryPreviewResponse, LayoutResult } from "../api/types";
import { App } from "../App";
import { useCanvasMutations } from "../hooks/useCanvasMutations";
import { CanvasPreviewBanner } from "./canvas/CanvasPreviewBanner";

class MockResizeObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
}

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", MockResizeObserver);
});

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const DOC_TWO_PAGES: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "doc_wlp6", title: "WLP-6 Canvas" },
  pages: [
    {
      id: "page_1",
      name: "Ingress",
      topology: {
        containers: [{ id: "vpc_1", kind: "vpc", label: "Main VPC" }],
        nodes: [
          { id: "alb", kind: "aws_service", label: "ALB", parent: "vpc_1", catalog_ref: { slug: "alb" } },
          { id: "ecs", kind: "aws_service", label: "ECS", parent: "vpc_1", catalog_ref: { slug: "ecs" } }
        ],
        edges: [{ id: "e_1", from: "alb", to: "ecs", direction: "one_way", label: "HTTP" }]
      }
    },
    {
      id: "page_2",
      name: "Data Tier",
      topology: { containers: [], nodes: [], edges: [] }
    }
  ]
};

const LAYOUT_P1: LayoutResult = {
  page_id: "page_1",
  bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "sha256:topo-1",
  full_fingerprint: "sha256:full-1",
  containers: {
    vpc_1: {
      outer_rect: { x: 20, y: 20, w: 420, h: 240 },
      header_rect: { x: 20, y: 20, w: 420, h: 28 },
      content_rect: { x: 32, y: 56, w: 396, h: 192 }
    }
  },
  nodes: {
    alb: { body_rect: { x: 60, y: 90, w: 64, h: 64 }, label_rect: { x: 60, y: 158, w: 64, h: 16 }, label_lines: ["ALB"] },
    ecs: { body_rect: { x: 240, y: 90, w: 64, h: 64 }, label_rect: { x: 240, y: 158, w: 64, h: 16 }, label_lines: ["ECS"] }
  },
  edges: {
    e_1: { points: [{ x: 124, y: 122 }, { x: 240, y: 122 }], label_rect: { x: 162, y: 112, w: 40, h: 18 } }
  }
};

function makeStubClient(): LocalCanvasApiClient {
  const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "test-token");
  vi.spyOn(client, "subscribeEvents").mockReturnValue(() => undefined);
  vi.spyOn(client, "getHealth").mockResolvedValue({
    api_version: "1",
    status: "ok",
    network_state: "local-only",
    catalog_asset_mode: "metadata-only"
  });
  vi.spyOn(client, "listSessionModels").mockResolvedValue([]);
  vi.spyOn(client, "listChatMessages").mockResolvedValue([]);
  vi.spyOn(client, "getCatalogMetadata").mockResolvedValue({
    api_version: "1",
    container_allowed_parents: {},
    services: [],
    quick_connect_slugs: [],
    builtin_containers: []
  });
  vi.spyOn(client, "searchCatalog").mockResolvedValue({
    api_version: "1",
    asset_mode: "metadata-only",
    results: []
  });
  vi.spyOn(client, "listDocuments").mockResolvedValue([
    { id: "doc_wlp6", title: "WLP-6 Canvas", document_revision: 1, topology_fingerprint: "sha256:topo-1", full_fingerprint: "sha256:full-1" }
  ]);
  vi.spyOn(client, "getLayout").mockResolvedValue({
    api_version: "1",
    document_revision: 1,
    topology_fingerprint: "sha256:topo-1",
    full_fingerprint: "sha256:full-1",
    document: DOC_TWO_PAGES,
    validation: { issues: [] },
    layouts: [LAYOUT_P1]
  });
  vi.spyOn(client, "listVersions").mockResolvedValue([]);
  vi.spyOn(client, "listMcpProposals").mockResolvedValue({ api_version: "1", schema_version: 1, proposals: [] });
  return client;
}

describe("Wave WLP-6: Snap-to-Grid, Clear Pins, Shortcuts, Preview Switcher & Discovery Preview", () => {
  it("toggles snapToGrid, sends adopt_visual_containment: false on Clear Pins Only, and handles ? ShortcutsModal guard (6E)", async () => {
    const client = makeStubClient();
    const autoLayoutSpy = vi.spyOn(client, "autoLayoutAtomic").mockResolvedValue({
      document: { ...DOC_TWO_PAGES, document_revision: 2 },
      summary: { id: "doc_wlp6", title: "WLP-6 Canvas", document_revision: 2, topology_fingerprint: "sha256:topo-1", full_fingerprint: "sha256:full-2" },
      version: { version_id: "v2", document_revision: 2, actor: "web-user", summary: "Cleared pins", created_at_epoch_secs: 1700000001 },
      validation: { issues: [] },
      topology_fingerprint: "sha256:topo-1",
      full_fingerprint: "sha256:full-2",
      layouts: [LAYOUT_P1],
      adopted_count: 0
    });

    render(<App client={client} />);
    const canvas = await screen.findByTestId("architecture-canvas");
    expect(canvas.getAttribute("data-snap-to-grid")).toBe("false");

    const snapBtn = screen.getByTestId("snap-grid-toggle");
    expect(snapBtn.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(snapBtn);
    expect(snapBtn.getAttribute("aria-pressed")).toBe("true");
    expect(canvas.getAttribute("data-snap-to-grid")).toBe("true");

    // App-level inline rename emits TopologyPatch update_node
    const topoSpy = vi.spyOn(client, "applyTopologyPatch").mockResolvedValue({
      document: DOC_TWO_PAGES,
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-2",
      summary: { id: "doc_wlp6", title: "WLP-6 Canvas", document_revision: 2, topology_fingerprint: "sha256:topo-2", full_fingerprint: "sha256:full-2" },
      version: { version_id: "v2", document_revision: 2, actor: "web-user", summary: "Renamed", created_at_epoch_secs: 1700000001 },
      validation: { issues: [] },
      layouts: [LAYOUT_P1]
    });
    fireEvent.doubleClick(await screen.findByTestId("node-label-alb"));
    const appNodeInput = await screen.findByTestId("node-rename-input-alb");
    fireEvent.change(appNodeInput, { target: { value: "Primary ALB" } });
    fireEvent.keyDown(appNodeInput, { key: "Enter" });
    await waitFor(() =>
      expect(topoSpy).toHaveBeenCalledWith(
        "doc_wlp6",
        expect.objectContaining({
          expected_document_revision: 1,
          patch: expect.objectContaining({
            operations: [{ op: "update_node", id: "alb", changes: { label: "Primary ALB" } }]
          })
        })
      )
    );

    fireEvent.click(screen.getByTestId("clear-pins-btn"));
    await waitFor(() =>
      expect(autoLayoutSpy).toHaveBeenCalledWith(
        "doc_wlp6",
        expect.objectContaining({ expected_document_revision: 2, page_id: "page_1", adopt_visual_containment: false })
      )
    );

    // Pressing '?' inside an <input> / <textarea> must NOT open ShortcutsModal
    fireEvent.click(screen.getByTestId("dock-ai"));
    const promptBox = await screen.findByLabelText("AI Prompt");
    fireEvent.keyDown(promptBox, { key: "?" });
    expect(screen.queryByTestId("shortcuts-modal")).toBeNull();

    // Pressing '?' on window opens ShortcutsModal
    fireEvent.keyDown(window, { key: "?" });
    expect(await screen.findByTestId("shortcuts-modal")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("shortcuts-modal")).toBeNull());

    // Opening via SettingsMenu -> Keyboard Shortcuts also opens ShortcutsModal
    fireEvent.click(screen.getByRole("button", { name: /Workspace settings, theme and history/i }));
    fireEvent.click(screen.getByTestId("settings-shortcuts-btn"));
    expect(await screen.findByTestId("shortcuts-modal")).toBeTruthy();
  });

  it("syncs multi-page AI preview switcher in CanvasPreviewBanner two-way with SpecCoverageSummary (6A)", async () => {
    const client = makeStubClient();
    const p1Layout: LayoutResult = {
      page_id: "page_1",
      bounds: { x: 0, y: 0, w: 500, h: 320 },
      topology_fingerprint: "fp-1",
      full_fingerprint: "ffp-1",
      containers: {},
      nodes: { n1: { body_rect: { x: 60, y: 60, w: 64, h: 64 }, label_rect: { x: 60, y: 128, w: 64, h: 16 }, label_lines: ["Page1Service"] } },
      edges: {}
    };
    const p2Layout: LayoutResult = {
      page_id: "page_2",
      bounds: { x: 0, y: 0, w: 500, h: 320 },
      topology_fingerprint: "fp-2",
      full_fingerprint: "ffp-2",
      containers: {},
      nodes: { n2: { body_rect: { x: 60, y: 60, w: 64, h: 64 }, label_rect: { x: 60, y: 128, w: 64, h: 16 }, label_lines: ["Page2Service"] } },
      edges: {}
    };
    const twoPageDoc: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 2,
      meta: { id: "doc_wlp6", title: "2-Page Preview" },
      pages: [
        { id: "page_1", name: "Edge", topology: { containers: [], nodes: [{ id: "n1", kind: "aws_service", label: "Page1Service" }], edges: [] } },
        { id: "page_2", name: "Data", topology: { containers: [], nodes: [{ id: "n2", kind: "aws_service", label: "Page2Service" }], edges: [] } }
      ]
    };
    vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_2p",
      document_id: "doc_wlp6",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      proposed_document: twoPageDoc,
      page_layouts: [p1Layout, p2Layout],
      provenance: { document_id: "doc_wlp6", base_document_revision: 1, base_topology_fingerprint: "sha256:topo-1", provider_id: "mock", model_id: "mock-v1" },
      diff: { patch_summary: "Two-page update" }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.click(await screen.findByText("Propose Semantic Patch"));

    const banner = await screen.findByTestId("canvas-preview-banner");
    const bannerSwitcher = within(banner).getByTestId("canvas-preview-page-switcher");
    expect(within(bannerSwitcher).getByTestId("canvas-preview-page-btn-page_1").getAttribute("aria-pressed")).toBe("true");

    // Click page_2 pill in banner -> switches canvas to Page2Service & syncs SpecCoverageSummary!
    fireEvent.click(within(bannerSwitcher).getByTestId("canvas-preview-page-btn-page_2"));
    expect(await screen.findByText("Page2Service")).toBeTruthy();
    expect(within(bannerSwitcher).getByTestId("canvas-preview-page-btn-page_2").getAttribute("aria-pressed")).toBe("true");
    const summary = await screen.findByTestId("spec-coverage-summary");
    expect(within(summary).getByTestId("preview-page-btn-page_2").className).toContain("border-[#FF9900]");
  });

  it("previews Discovery on Canvas with summary and saves via saveDocument on Approve & Save Discovery (6B) + multi-page AI banner pills (6A)", async () => {
    const client = makeStubClient();
    const discDoc: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 1,
      meta: { id: "disc_doc_1", title: "Discovered Account", default_region: "us-west-2" },
      pages: [
        {
          id: "page_main",
          name: "Discovered",
          topology: {
            containers: [{ id: "vpc_disc", kind: "vpc", label: "Discovered VPC" }],
            nodes: [{ id: "ec2_1", kind: "aws_service", label: "EC2 Web", parent: "vpc_disc", catalog_ref: { slug: "ec2" } }],
            edges: []
          }
        }
      ]
    };
    const discLayout: LayoutResult = {
      page_id: "page_main",
      bounds: { x: 0, y: 0, w: 500, h: 320 },
      topology_fingerprint: "fp-disc",
      full_fingerprint: "ffp-disc",
      containers: {
        vpc_disc: { outer_rect: { x: 20, y: 20, w: 300, h: 200 }, header_rect: { x: 20, y: 20, w: 300, h: 28 }, content_rect: { x: 32, y: 56, w: 276, h: 152 } }
      },
      nodes: {
        ec2_1: { body_rect: { x: 80, y: 80, w: 64, h: 64 }, label_rect: { x: 80, y: 148, w: 64, h: 16 }, label_lines: ["EC2 Web"] }
      },
      edges: {}
    };
    const discResp: DiscoveryPreviewResponse = {
      api_version: "1",
      scan_id: "scan_wlp6",
      provenance: { scan_id: "scan_wlp6", target_kind: "mock", region: "us-west-2" },
      merge_summary: { added_nodes: 1, added_containers: 1 },
      unknown_resource_ids: [],
      partial_failures: [],
      validation: { issues: [] },
      proposed_document: discDoc,
      layout_preview: discLayout,
      requires_approval: true
    };
    vi.spyOn(client, "getDiscoveryTargets").mockResolvedValue({
      api_version: "1",
      targets: [{ target: "mock", kind: "mock", available: true, supports_local: true, capabilities: {} }],
      aws_profiles: [],
      credential_source: "mock",
      redacted_status: "ok"
    });
    vi.spyOn(client, "runDiscoveryPreview").mockResolvedValue(discResp);
    const saveSpy = vi.spyOn(client, "saveDocument").mockResolvedValue({
      document: { id: "disc_doc_1", title: "Discovered Account", document_revision: 1, topology_fingerprint: "fp-disc", full_fingerprint: "ffp-disc" },
      version: { version_id: "v_disc", document_revision: 1, actor: "web-user", summary: "Approved AWS discovery preview", created_at_epoch_secs: 1700000010 }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /^Discovery/i }));
    fireEvent.click(await screen.findByTestId("discovery-run-btn"));

    const previewBtn = await screen.findByTestId("discovery-preview-canvas-btn");
    fireEvent.click(previewBtn);

    const banner = await screen.findByTestId("canvas-preview-banner");
    expect(banner.textContent).toContain("1 nodes · 1 containers · us-west-2");
    expect(saveSpy).not.toHaveBeenCalled();

    fireEvent.click(within(banner).getByRole("button", { name: /Approve & Save Discovery/i }));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledWith(discDoc, null, "Approved AWS discovery preview"));
    await waitFor(() => expect(screen.queryByTestId("canvas-preview-banner")).toBeNull());
  });

  it("renders previewPages switcher in CanvasPreviewBanner (6A)", () => {
    const onSelectPage = vi.fn();
    render(
      <CanvasPreviewBanner
        overlay={{
          active: true,
          summary: "2 pages",
          previewPages: [
            { id: "page_1", name: "Edge" },
            { id: "page_2", name: "Data" }
          ],
          activePreviewPageId: "page_1",
          onSelectPreviewPage: onSelectPage
        }}
      />
    );
    const switcher = screen.getByTestId("canvas-preview-page-switcher");
    expect(within(switcher).getByTestId("canvas-preview-page-btn-page_1").getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(within(switcher).getByTestId("canvas-preview-page-btn-page_2"));
    expect(onSelectPage).toHaveBeenCalledWith("page_2");
  });

  it("persists clipboardRef across activePageId switches and clears it on activeDocId change (6D)", async () => {
    const applyTopologyPatch = vi.fn().mockResolvedValue({
      document: DOC_TWO_PAGES,
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-2",
      summary: { id: "doc_wlp6", title: "WLP-6 Canvas", document_revision: 2, topology_fingerprint: "sha256:topo-2", full_fingerprint: "sha256:full-2" },
      version: { version_id: "v2", document_revision: 2, actor: "web-user", summary: "Pasted", created_at_epoch_secs: 1700000002 },
      validation: { issues: [] },
      layouts: [LAYOUT_P1]
    });
    const applyLayoutPatch = vi.fn().mockResolvedValue({
      document: DOC_TWO_PAGES,
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-3",
      summary: { id: "doc_wlp6", title: "WLP-6 Canvas", document_revision: 3, topology_fingerprint: "sha256:topo-2", full_fingerprint: "sha256:full-3" },
      version: { version_id: "v3", document_revision: 3, actor: "web-user", summary: "Pinned", created_at_epoch_secs: 1700000003 },
      layouts: [LAYOUT_P1]
    });
    const client = makeStubClient();
    client.applyTopologyPatch = applyTopologyPatch;
    client.applyLayoutPatch = applyLayoutPatch;

    const latestDocRef = {
      current: {
        docId: "doc_wlp6",
        revision: 1,
        topoFp: "sha256:topo-1",
        fullFp: "sha256:full-1",
        pageId: "page_1",
        doc: DOC_TWO_PAGES,
        layout: LAYOUT_P1
      }
    };
    let apiHandle: ReturnType<typeof useCanvasMutations> | null = null;
    const Harness: React.FC<{ docId: string }> = ({ docId }) => {
      apiHandle = useCanvasMutations({
        api: client,
        activeDocId: docId,
        selected: null,
        setSelected: vi.fn(),
        latestDocRef,
        viewportCenterRef: { current: null },
        enqueueWrite: async (t) => t(),
        commitDocState: vi.fn(),
        setDocuments: vi.fn(),
        setVersions: vi.fn(),
        refreshDocLists: vi.fn().mockResolvedValue(undefined),
        loadDocument: vi.fn().mockResolvedValue(undefined),
        setBusy: vi.fn(),
        showInfo: vi.fn(),
        showError: vi.fn()
      });
      return null;
    };

    const { rerender } = render(<Harness docId="doc_wlp6" />);
    apiHandle!.handleCopySelected(["alb"]);

    // Switch page within same doc -> paste still works and strips missing parent vpc_1
    latestDocRef.current = { ...latestDocRef.current, pageId: "page_2" };
    apiHandle!.handlePasteClipboard();
    await waitFor(() => expect(applyTopologyPatch).toHaveBeenCalledTimes(1));
    expect(applyTopologyPatch.mock.calls[0][1].patch.target_page_id).toBe("page_2");

    // Switch activeDocId -> clipboardRef clears so paste is a no-op
    rerender(<Harness docId="doc_other" />);
    latestDocRef.current = { ...latestDocRef.current, docId: "doc_other", pageId: "page_1" };
    apiHandle!.handlePasteClipboard();
    expect(applyTopologyPatch).toHaveBeenCalledTimes(1);
  });
});

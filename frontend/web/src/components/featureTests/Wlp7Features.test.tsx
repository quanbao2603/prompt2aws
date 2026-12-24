import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiClientError, LocalCanvasApiClient } from "../../api/client";
import type {
  ArchitectureDocument,
  ArchitectureFinding,
  LayoutResult,
  VersionDiffResponseDto
} from "../../api/types";
import { App } from "../../App";
import { FindingsWorkbenchView } from "../governance/FindingsView";
import { buildFindingAiPatchPrompt } from "../governance/promptPreset";
import { buildVersionPreviewDiff, VersionHistoryModal } from "../modals/VersionHistoryModal";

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

const DOC_LIVE: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 3,
  meta: { id: "doc_wlp7", title: "WLP-7 Canvas" },
  pages: [
    {
      id: "page_1",
      name: "Ingress",
      topology: {
        containers: [{ id: "vpc_1", kind: "vpc", label: "Main VPC" }],
        nodes: [
          { id: "alb", kind: "aws_service", label: "ALB", parent: "vpc_1", catalog_ref: { slug: "alb" } },
          { id: "rds", kind: "aws_service", label: "RDS", parent: "vpc_1", catalog_ref: { slug: "rds" } }
        ],
        edges: []
      }
    }
  ]
};

const DOC_SNAPSHOT: ArchitectureDocument = {
  ...DOC_LIVE,
  document_revision: 2,
  pages: [
    {
      id: "page_1",
      name: "Ingress",
      topology: {
        containers: [{ id: "vpc_1", kind: "vpc", label: "Main VPC" }],
        nodes: [
          { id: "alb", kind: "aws_service", label: "ALB", parent: "vpc_1", catalog_ref: { slug: "alb" } },
          { id: "waf", kind: "aws_service", label: "WAF", parent: "vpc_1", catalog_ref: { slug: "waf" } }
        ],
        edges: []
      }
    },
    {
      id: "page_2",
      name: "Async",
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
    rds: { body_rect: { x: 220, y: 90, w: 64, h: 64 }, label_rect: { x: 220, y: 158, w: 64, h: 16 }, label_lines: ["RDS"] }
  },
  edges: {}
};

const SNAPSHOT_LAYOUT_P1: LayoutResult = {
  ...LAYOUT_P1,
  nodes: {
    alb: LAYOUT_P1.nodes.alb,
    waf: { body_rect: { x: 220, y: 90, w: 64, h: 64 }, label_rect: { x: 220, y: 158, w: 64, h: 16 }, label_lines: ["WAF"] }
  }
};

const SNAPSHOT_LAYOUT_P2: LayoutResult = {
  page_id: "page_2",
  bounds: { x: 0, y: 0, w: 500, h: 320 },
  topology_fingerprint: "sha256:topo-2",
  full_fingerprint: "sha256:full-2",
  containers: {},
  nodes: {},
  edges: {}
};

const SAMPLE_DIFF: VersionDiffResponseDto = {
  api_version: "1",
  document_id: "doc_wlp7",
  live_revision: 3,
  version_id: "ver_2",
  version_revision: 2,
  summary: {
    added_pages: ["page_2"],
    removed_pages: [],
    updated_pages: ["page_1"],
    added_nodes: 1,
    removed_nodes: 1,
    updated_nodes: 0,
    added_containers: 0,
    removed_containers: 0,
    updated_containers: 0,
    added_edges: 0,
    removed_edges: 0,
    updated_edges: 0,
    layout_only_nodes: 1,
    layout_only_containers: 0,
    layout_only_edges: 0
  },
  pages: [
    {
      page_id: "page_1",
      page_name: "Ingress",
      status: "modified",
      added_node_ids: ["waf"],
      removed_node_ids: ["rds"],
      updated_node_ids: [],
      added_container_ids: [],
      removed_container_ids: [],
      updated_container_ids: [],
      added_edge_ids: [],
      removed_edge_ids: [],
      updated_edge_ids: [],
      layout_only_node_ids: ["alb"],
      layout_only_container_ids: [],
      layout_only_edge_ids: []
    },
    {
      page_id: "page_2",
      page_name: "Async",
      status: "added",
      added_node_ids: [],
      removed_node_ids: [],
      updated_node_ids: [],
      added_container_ids: [],
      removed_container_ids: [],
      updated_container_ids: [],
      added_edge_ids: [],
      removed_edge_ids: [],
      updated_edge_ids: [],
      layout_only_node_ids: [],
      layout_only_container_ids: [],
      layout_only_edge_ids: []
    }
  ],
  snapshot_document: DOC_SNAPSHOT,
  page_layouts: [SNAPSHOT_LAYOUT_P1, SNAPSHOT_LAYOUT_P2],
  layout_unavailable_reason: null
};

const SAMPLE_FINDING: ArchitectureFinding = {
  finding_id: "f_waf_1",
  rule_id: "SEC-WAF-MISSING-001",
  pillar: "security",
  severity: "high",
  status: "open",
  affected_ids: ["alb"],
  title: "Attach AWS WAF to public ALB",
  rationale: "Public load balancer has no WAF ACL attached.",
  evidence: [],
  remediation: [{ step: "Create WAFv2 WebACL and associate with alb", target_id: "alb" }],
  confidence: "high",
  source_fingerprint: "sha256:topo-1",
  rule_version: "1",
  autofix_available: false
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
  vi.spyOn(client, "listSessionModels").mockResolvedValue([
    {
      id: "m_test_mock",
      provider_preset: "Mock",
      protocol: "mock",
      model_id: "mock-v1",
      has_api_key: true,
      storage_mode: "memory"
    }
  ]);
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
    { id: "doc_wlp7", title: "WLP-7 Canvas", document_revision: 3, topology_fingerprint: "sha256:topo-1", full_fingerprint: "sha256:full-1" }
  ]);
  vi.spyOn(client, "getLayout").mockResolvedValue({
    api_version: "1",
    document_revision: 3,
    topology_fingerprint: "sha256:topo-1",
    full_fingerprint: "sha256:full-1",
    document: DOC_LIVE,
    validation: { issues: [] },
    layouts: [LAYOUT_P1]
  });
  vi.spyOn(client, "listVersions").mockResolvedValue([
    {
      version_id: "ver_2",
      document_revision: 2,
      actor: "web-user",
      summary: "Before RDS",
      created_at_epoch_secs: 1700000002
    }
  ]);
  vi.spyOn(client, "listMcpProposals").mockResolvedValue({ api_version: "1", schema_version: 1, proposals: [] });
  return client;
}

describe("Wave WLP-7: Version Diff Preview & Findings Send to AI Patch", () => {
  it("VersionHistoryModal inspects diff without conflating layout-only with removed and triggers Preview on Canvas (7A)", async () => {
    const onInspectDiff = vi.fn().mockResolvedValue({
      ...SAMPLE_DIFF,
      layout_unavailable_reason: "Validation blocked layout on snapshot"
    });
    const onPreviewVersion = vi.fn();

    render(
      <VersionHistoryModal
        open
        versions={[
          {
            version_id: "ver_2",
            document_revision: 2,
            actor: "web-user",
            summary: "Before RDS",
            created_at_epoch_secs: 1700000002
          }
        ]}
        currentRevision={3}
        busy={false}
        onClose={vi.fn()}
        onRestore={vi.fn()}
        onInspectDiff={onInspectDiff}
        onPreviewVersion={onPreviewVersion}
      />
    );

    fireEvent.click(screen.getByTestId("version-inspect-diff-btn-ver_2"));
    await waitFor(() => expect(onInspectDiff).toHaveBeenCalledWith("ver_2"));

    const diffPanel = await screen.findByTestId("version-diff-panel-ver_2");
    expect(diffPanel.textContent).toContain("+1 -1 ~0 · layout-only 1");
    expect(diffPanel.textContent).toContain("Validation blocked layout on snapshot");

    const diffSets = buildVersionPreviewDiff(SAMPLE_DIFF);
    expect(diffSets.addedNodes?.has("waf")).toBe(true);
    expect(diffSets.deletedNodes?.has("rds")).toBe(true);
    expect(diffSets.deletedNodes?.has("alb")).toBe(false);

    fireEvent.click(screen.getByTestId("version-preview-canvas-btn-ver_2"));
    expect(onPreviewVersion).toHaveBeenCalledTimes(1);
    const slot = onPreviewVersion.mock.calls[0][0];
    expect(slot.versionId).toBe("ver_2");
    expect(slot.diff?.deletedNodes?.has("alb")).toBe(false);
    expect(slot.diff?.deletedNodes?.has("rds")).toBe(true);
  });

  it("App version preview activates CanvasPreviewBanner with page switcher and Approve Restore / Discard (7A)", async () => {
    const client = makeStubClient();
    const diffSpy = vi.spyOn(client, "getVersionDiff").mockResolvedValue(SAMPLE_DIFF);
    const restoreSpy = vi.spyOn(client, "restoreVersion").mockResolvedValue({
      document: { ...DOC_SNAPSHOT, document_revision: 4 },
      version: { version_id: "ver_4", document_revision: 4, actor: "web-user", summary: "Restored ver_2", created_at_epoch_secs: 1700000010 }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    fireEvent.change(await screen.findByTestId("quick-search-input"), { target: { value: "Version History" } });
    fireEvent.click(await screen.findByTestId("quick-search-item-action-version-history"));

    fireEvent.click(await screen.findByTestId("version-inspect-diff-btn-ver_2"));
    await waitFor(() => expect(diffSpy).toHaveBeenCalledWith("doc_wlp7", "ver_2"));

    fireEvent.click(await screen.findByTestId("version-preview-canvas-btn-ver_2"));

    const banner = await screen.findByTestId("canvas-preview-banner");
    expect(banner.textContent).toContain("Version Preview: r2");
    expect(within(banner).getByTestId("canvas-preview-page-switcher")).toBeTruthy();
    expect(within(banner).getByRole("button", { name: /Discard/i })).toBeTruthy();

    fireEvent.click(within(banner).getByRole("button", { name: /Approve Restore/i }));
    await waitFor(() => expect(restoreSpy).toHaveBeenCalledWith("doc_wlp7", "ver_2", 3));
    await waitFor(() => expect(screen.queryByTestId("canvas-preview-banner")).toBeNull());
  });

  it("App version preview Approve Restore routes 409 conflict to ConflictResolutionModal (7A)", async () => {
    const client = makeStubClient();
    vi.spyOn(client, "getVersionDiff").mockResolvedValue(SAMPLE_DIFF);
    vi.spyOn(client, "restoreVersion").mockRejectedValue(
      new ApiClientError(409, "APP_REVISION_CONFLICT", "Document modified concurrently")
    );

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    fireEvent.change(await screen.findByTestId("quick-search-input"), { target: { value: "Version History" } });
    fireEvent.click(await screen.findByTestId("quick-search-item-action-version-history"));
    fireEvent.click(await screen.findByTestId("version-inspect-diff-btn-ver_2"));
    fireEvent.click(await screen.findByTestId("version-preview-canvas-btn-ver_2"));

    const banner = await screen.findByTestId("canvas-preview-banner");
    fireEvent.click(within(banner).getByRole("button", { name: /Approve Restore/i }));
    expect(await screen.findByTestId("conflict-resolution-modal")).toBeTruthy();
  });

  it("FindingsView builds structured prompt and Send to AI Patch opens drawer in patch mode without calling AI API (7B)", async () => {
    const prompt = buildFindingAiPatchPrompt(SAMPLE_FINDING);
    expect(prompt).toContain("SEC-WAF-MISSING-001");
    expect(prompt).toContain("HIGH");
    expect(prompt).toContain("security");
    expect(prompt).toContain("alb");
    expect(prompt).toContain("Create WAFv2 WebACL and associate with alb");

    const onSendFindingToAi = vi.fn();
    const client = makeStubClient();
    vi.spyOn(client, "getReview").mockResolvedValue({
      document_id: "doc_wlp7",
      document_revision: 3,
      bundle: {
        review: {
          engine_version: "wa/1",
          ruleset_version: "wa-rules/1",
          ruleset_hash: "sha256:rules12345678901234567890",
          document_id: "doc_wlp7",
          document_revision: 3,
          topology_fingerprint: "sha256:topo-1",
          strict_guardrails: false,
          guardrail_passed: false,
          summary: {
            total_findings: 1,
            open_count: 1,
            unknown_count: 0,
            waived_count: 0,
            expired_waivers_count: 0,
            not_applicable_count: 0,
            blocking_guardrails: 1,
            by_severity: { high: 1 },
            by_pillar: { security: 1 }
          },
          findings: [SAMPLE_FINDING]
        },
        pricing: {
          engine_version: "p2a-pricing/1",
          price_source: "offline",
          effective_date: "2026-12-01",
          ttl_days: 30,
          confidence: "estimate",
          currency: "USD",
          region: "us-east-1",
          document_id: "doc_wlp7",
          document_revision: 3,
          topology_fingerprint: "sha256:topo-1",
          line_items: [],
          totals_by_container: {},
          total_monthly_usd_min: 10,
          total_monthly_usd_est: 20,
          total_monthly_usd_max: 30,
          unpriced_node_ids: []
        },
        markdown_report: "# Review"
      }
    });
    vi.spyOn(client, "validateIac").mockResolvedValue({
      document_id: "doc_wlp7",
      files_validated: 1,
      report: { valid: true, mode: "offline", files_hashes: {}, block_count: 1, resource_addresses: [], diagnostics: [] }
    });

    const { unmount } = render(
      <FindingsWorkbenchView
        api={client}
        docId="doc_wlp7"
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
        onSendFindingToAi={onSendFindingToAi}
      />
    );
    fireEvent.click(await screen.findByTestId("finding-send-ai-btn-0"));
    expect(onSendFindingToAi).toHaveBeenCalledWith(prompt, ["alb"]);
    unmount();

    const proposeSpy = vi.spyOn(client, "proposeAiEdit");
    const generateSpy = vi.spyOn(client, "generateAiArchitecture");
    const askSpy = vi.spyOn(client, "askAiQuestion");
    const commitSpy = vi.spyOn(client, "commitAiProposal");

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Findings/i }));
    fireEvent.click(await screen.findByTestId("finding-send-ai-btn-0"));

    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
    const drawer = await screen.findByTestId("ai-assistant-drawer");
    const promptBox = (await within(drawer).findByLabelText("AI Prompt")) as HTMLTextAreaElement;
    expect(promptBox.value).toContain("SEC-WAF-MISSING-001");
    expect(promptBox.value).toContain("alb");
    expect(promptBox.value).toContain("Create WAFv2 WebACL and associate with alb");
    expect(document.activeElement).toBe(promptBox);
    // Patch mode submits via "Propose Semantic Patch" button
    expect(within(drawer).getByText("Propose Semantic Patch")).toBeTruthy();
    expect(proposeSpy).not.toHaveBeenCalled();
    expect(generateSpy).not.toHaveBeenCalled();
    expect(askSpy).not.toHaveBeenCalled();
    expect(commitSpy).not.toHaveBeenCalled();
  });

  it("clears Finding/Bottleneck highlight from canvas after Approve & Commit of AI fix", async () => {
    const client = makeStubClient();
    vi.spyOn(client, "getReview").mockResolvedValue({
      document_id: "doc_wlp7",
      document_revision: 3,
      bundle: {
        review: {
          engine_version: "wa/1",
          ruleset_version: "wa-rules/1",
          ruleset_hash: "sha256:rules12345678901234567890",
          document_id: "doc_wlp7",
          document_revision: 3,
          topology_fingerprint: "sha256:topo-1",
          strict_guardrails: false,
          guardrail_passed: false,
          summary: {
            total_findings: 1,
            open_count: 1,
            unknown_count: 0,
            waived_count: 0,
            expired_waivers_count: 0,
            not_applicable_count: 0,
            blocking_guardrails: 1,
            by_severity: { high: 1 },
            by_pillar: { security: 1 }
          },
          findings: [SAMPLE_FINDING]
        },
        pricing: {
          engine_version: "p2a-pricing/1",
          price_source: "offline",
          effective_date: "2026-12-01",
          ttl_days: 30,
          confidence: "estimate",
          currency: "USD",
          region: "us-east-1",
          document_id: "doc_wlp7",
          document_revision: 3,
          topology_fingerprint: "sha256:topo-1",
          line_items: [],
          totals_by_container: {},
          total_monthly_usd_min: 10,
          total_monthly_usd_est: 20,
          total_monthly_usd_max: 30,
          unpriced_node_ids: []
        },
        markdown_report: "# Review"
      }
    });
    vi.spyOn(client, "validateIac").mockResolvedValue({
      document_id: "doc_wlp7",
      files_validated: 1,
      report: { valid: true, mode: "offline", files_hashes: {}, block_count: 1, resource_addresses: [], diagnostics: [] }
    });
    vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_fix_waf",
      document_id: "doc_wlp7",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      provenance: {
        document_id: "doc_wlp7",
        base_document_revision: 3,
        base_topology_fingerprint: "sha256:topo-1",
        provider_id: "mock",
        model_id: "mock-v1"
      },
      proposed_document: {
        ...DOC_LIVE,
        document_revision: 4,
        pages: [
          {
            ...DOC_LIVE.pages[0],
            topology: {
              ...DOC_LIVE.pages[0].topology,
              nodes: [
                ...DOC_LIVE.pages[0].topology.nodes,
                { id: "waf", kind: "aws_service", label: "AWS WAF", parent: "vpc_1", catalog_ref: { slug: "waf" } }
              ]
            }
          }
        ]
      },
      page_layouts: [LAYOUT_P1],
      diff: {
        patch_summary: "Attach AWS WAF to public ALB",
        bullet_lines: ["+ add_node waf (AWS WAF)"],
        has_destructive_deletes: false
      }
    });
    const commitSpy = vi.spyOn(client, "commitAiProposal").mockResolvedValue({
      document: { ...DOC_LIVE, document_revision: 4 },
      version: {
        version_id: "ver_4",
        document_revision: 4,
        actor: "web-user",
        summary: "Attach AWS WAF to public ALB",
        created_at_epoch_secs: 1700000100
      }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Findings/i }));
    fireEvent.click(await screen.findByTestId("finding-send-ai-btn-0"));

    await screen.findByTestId("architecture-canvas");
    expect(await screen.findByTestId("clear-highlighted-nodes-pill")).toBeTruthy();

    const drawer = await screen.findByTestId("ai-assistant-drawer");
    fireEvent.click(await within(drawer).findByText("Propose Semantic Patch"));
    const card = await screen.findByTestId("ai-proposal-card");
    expect(card).toBeTruthy();

    const approveBtn = within(card).getByRole("button", { name: /Approve & Commit/i });
    fireEvent.click(approveBtn);
    await waitFor(() => expect(commitSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByTestId("clear-highlighted-nodes-pill")).toBeNull());
  });
});

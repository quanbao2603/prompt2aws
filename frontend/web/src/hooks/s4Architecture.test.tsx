import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiClientError, createLocalCanvasApiClient, type LocalCanvasApiPort } from "../api/client";
import {
  ALLOWED_DRIFT_IAC_EXTS,
  ALLOWED_IMPORT_EXTS,
  MAX_IAC_FILE_BYTES,
  MAX_IMPORT_BYTES,
  resolveProtocolLimits
} from "../api/limits";
import type { SseSubscriptionOptions } from "../api/transport";
import type {
  ArchitectureDocument,
  ArchitectureFinding,
  HistoryCursorDto,
  LayoutResult,
  SseEnvelope
} from "../api/types";
import { formatProposalChatSummary } from "../components/ai/proposalViewModel";
import {
  buildFindingAiPatchPrompt,
  createDefaultWaiverDraft,
  WAIVER_DEFAULTS
} from "../components/governance/promptPreset";
import { useActiveDocumentState } from "./document/useActiveDocumentState";
import { useCatalogIndex } from "./document/useCatalogIndex";
import { useDocumentHistoryState } from "./document/useDocumentHistoryState";
import { useWorkbenchState } from "./useWorkbenchState";
import { useWorkspaceSession, type WorkspaceSessionEvent } from "./document/useWorkspaceSession";

function makeDoc(id: string, rev = 1): ArchitectureDocument {
  return {
    schema_version: 2,
    document_revision: rev,
    meta: { id, title: `Doc ${id}` },
    pages: [{ id: "page_main", name: "Main", topology: { containers: [], nodes: [], edges: [] } }]
  };
}

function makeLayout(pageId = "page_main"): LayoutResult {
  return {
    page_id: pageId,
    bounds: { x: 0, y: 0, w: 600, h: 400 },
    topology_fingerprint: "sha256:topo-1",
    full_fingerprint: "sha256:full-1",
    containers: {},
    nodes: {},
    edges: {}
  };
}

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
  vi.restoreAllMocks();
});

describe("Wave S4-4: Split hooks, zero cbRef runtime, limits & presets", () => {
  it("useCatalogIndex hydrates health/capabilities/catalog/icons and stays <= 15 returned keys", async () => {
    const showInfo = vi.fn();
    const showError = vi.fn();
    const onAfterSync = vi.fn().mockResolvedValue(undefined);
    const api = {
      getHealth: vi.fn().mockResolvedValue({
        api_version: "1",
        status: "ok",
        network_state: "local-only" as const,
        catalog_asset_mode: "with-assets",
        capabilities: { edge_description: true, max_edge_description_bytes: 16384 }
      }),
      searchCatalog: vi.fn().mockResolvedValue({
        api_version: "1",
        asset_mode: "with-assets",
        results: [
          {
            id: "aws-s3",
            kind: "aws_service",
            name: "Amazon S3",
            slug: "amazon-s3",
            aka: "S3",
            asset: "icons/s3.svg"
          }
        ]
      }),
      getCatalogMetadata: vi.fn().mockResolvedValue({
        api_version: "1",
        container_allowed_parents: {},
        services: [],
        quick_connect_slugs: ["amazon-s3"],
        builtin_containers: []
      }),
      syncCatalog: vi.fn().mockResolvedValue({
        api_version: "1",
        sync: {
          cache_dir: ".cache",
          asset_mode: "with-assets",
          release_date: "2026-12-01",
          content_hash: "sha256:cat",
          archive_sha256: "sha256:zip",
          total_icons: 120,
          svg_assets_written: 120,
          unchanged: false
        }
      })
    };

    const { result } = renderHook(() => useCatalogIndex({ api, showInfo, showError }));
    expect(Object.keys(result.current).length).toBeLessThanOrEqual(15);

    await act(async () => {
      await result.current.refreshCatalogIndex();
    });

    expect(result.current.networkState).toBe("local-only");
    expect(result.current.catalogMode).toBe("with-assets");
    expect(result.current.capabilities?.edge_description).toBe(true);
    expect(result.current.iconAssetBySlug["amazon-s3"]).toBe("icons/s3.svg");
    expect(result.current.iconAssetBySlug["s3"]).toBe("icons/s3.svg");

    await act(async () => {
      await result.current.handleSyncCatalog(onAfterSync);
    });
    expect(result.current.catalogRevision).toBe(1);
    expect(onAfterSync).toHaveBeenCalledTimes(1);
    expect(showInfo).toHaveBeenCalledWith(expect.stringContaining("Synced 120 AWS icons"));
  });

  it("useWorkspaceSession manages SSE pub-sub, hash sync, online/offline, toasts/banners, and <= 15 keys", () => {
    let emitSse: ((env: SseEnvelope) => void) | null = null;
    let sseOpts: SseSubscriptionOptions | undefined;
    const unsubscribeMock = vi.fn();
    const api = {
      subscribeEvents: vi.fn((cb: (env: SseEnvelope) => void, opts?: SseSubscriptionOptions) => {
        emitSse = cb;
        sseOpts = opts;
        return unsubscribeMock;
      })
    };

    window.history.replaceState(null, "", "/#doc=doc_init&proposal=prop_42");
    const { result, unmount } = renderHook(() => useWorkspaceSession(api));
    expect(Object.keys(result.current).length).toBeLessThanOrEqual(15);
    expect(result.current.deepLinkProposalId).toBe("prop_42");

    const received: WorkspaceSessionEvent[] = [];
    let unsubBus: () => void = () => undefined;
    act(() => {
      unsubBus = result.current.subscribeSessionEvents((ev) => received.push(ev));
    });

    act(() => {
      emitSse?.({ schema_version: 1, event: "ai_progress", data: { stage: "running" } });
      sseOpts?.onStatusChange?.(false);
      sseOpts?.onSessionExpired?.();
    });
    expect(received).toEqual([
      { type: "sse", envelope: { schema_version: 1, event: "ai_progress", data: { stage: "running" } } },
      { type: "sse_status", connected: false }
    ]);
    expect(result.current.banner?.code).toBe("SESSION_EXPIRED");

    act(() => {
      result.current.syncLocationHash("doc_abc", "page_2");
    });
    expect(window.location.pathname).toBe("/docs/doc_abc");
    expect(window.location.search).toBe("?page=page_2");
    expect(window.location.hash).toBe("#proposal=prop_42");

    act(() => {
      result.current.clearDeepLinkProposal();
    });
    expect(result.current.deepLinkProposalId).toBe("");
    expect(window.location.pathname).toBe("/docs/doc_abc");
    expect(window.location.search).toBe("?page=page_2");
    expect(window.location.hash).toBe("");

    act(() => {
      window.dispatchEvent(new Event("offline"));
    });
    expect(result.current.browserOffline).toBe(true);

    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    expect(result.current.browserOffline).toBe(false);
    expect(received.some((e) => e.type === "online")).toBe(true);

    unsubBus();
    unmount();
    expect(unsubscribeMock).toHaveBeenCalledTimes(1);
  });

  it("useActiveDocumentState and useDocumentHistoryState maintain <= 15 keys, serialized CAS queue, and history cursor", async () => {
    let cachedCursor: HistoryCursorDto | null = {
      current_version_id: "ver_2",
      can_undo: true,
      can_redo: false,
      redo_count: 0
    };
    const doc1 = makeDoc("doc_1", 2);
    const layout1 = makeLayout("page_main");

    const api = {
      listDocuments: vi.fn().mockResolvedValue([
        { id: "doc_1", title: "Doc doc_1", document_revision: 2, topology_fingerprint: "sha256:topo-1", full_fingerprint: "sha256:full-1" }
      ]),
      getLayout: vi.fn().mockResolvedValue({
        api_version: "1",
        document_revision: 2,
        topology_fingerprint: "sha256:topo-1",
        full_fingerprint: "sha256:full-1",
        document: doc1,
        validation: { issues: [] },
        layouts: [layout1]
      }),
      resetSample: vi.fn(),
      listVersions: vi.fn().mockResolvedValue([
        { version_id: "ver_2", document_revision: 2, actor: "web-user", summary: "v2", created_at_epoch_secs: 100 }
      ]),
      getCachedHistoryCursor: vi.fn(() => cachedCursor)
    };

    const sessionBus = {
      showInfo: vi.fn(),
      showError: vi.fn(),
      syncLocationHash: vi.fn(),
      readAndSyncDeepLink: vi.fn(() => ({ docId: "", pageId: "", tab: "canvas" as const, home: false, proposalId: "" })),
      subscribeSessionEvents: vi.fn(() => () => undefined),
      emitSessionEvent: vi.fn()
    };

    const { result } = renderHook(() => {
      const history = useDocumentHistoryState(api);
      const doc = useActiveDocumentState({
        api,
        session: sessionBus,
        history,
        onClearSelection: vi.fn(),
        setBusy: vi.fn(),
        triggerFit: vi.fn()
      });
      return { history, doc };
    });

    expect(Object.keys(result.current.history).length).toBeLessThanOrEqual(15);
    expect(Object.keys(result.current.doc).length).toBeLessThanOrEqual(15);

    await act(async () => {
      await result.current.doc.refreshDocuments();
    });
    expect(sessionBus.emitSessionEvent).toHaveBeenCalledWith({ type: "doc_loading" });
    expect(result.current.doc.activeDocId).toBe("doc_1");
    expect(result.current.doc.revision).toBe(2);
    expect(result.current.history.versions).toHaveLength(1);
    expect(result.current.history.historyCursor?.can_undo).toBe(true);

    // Serialized write queue recovers cleanly even after a failed task
    const order: string[] = [];
    await act(async () => {
      const p1 = result.current.doc.enqueueWrite(async () => {
        order.push("first");
        throw new Error("boom");
      });
      const p2 = result.current.doc.enqueueWrite(async () => {
        order.push("second");
      });
      await expect(p1).rejects.toThrow("boom");
      await p2;
    });
    expect(order).toEqual(["first", "second"]);

    cachedCursor = { current_version_id: "ver_1", can_undo: false, can_redo: true, redo_count: 1 };
    act(() => {
      result.current.history.syncVersions([], "doc_1");
    });
    expect(result.current.history.historyCursor?.can_redo).toBe(true);
  });

  it("useWorkbenchState connects SSE and conflict recovery without cbRef circular bridge", async () => {
    let emitSse: ((env: SseEnvelope) => void) | null = null;
    const client: LocalCanvasApiPort = createLocalCanvasApiClient({
      json: { requestJson: vi.fn().mockRejectedValue(new Error("Unexpected JSON call")) },
      events: {
        subscribeEvents: (cb) => {
          emitSse = cb;
          return () => undefined;
        }
      }
    });
    vi.spyOn(client, "getHealth").mockResolvedValue({
      api_version: "1",
      status: "ok",
      network_state: "local-only",
      catalog_asset_mode: "metadata-only"
    });
    vi.spyOn(client, "searchCatalog").mockResolvedValue({ api_version: "1", asset_mode: "metadata-only", results: [] });
    vi.spyOn(client, "getCatalogMetadata").mockResolvedValue({
      api_version: "1",
      container_allowed_parents: {},
      services: [],
      quick_connect_slugs: [],
      builtin_containers: []
    });
    vi.spyOn(client, "listDocuments").mockResolvedValue([
      { id: "doc_wb", title: "WB", document_revision: 1, topology_fingerprint: "sha256:t", full_fingerprint: "sha256:f" }
    ]);
    vi.spyOn(client, "getLayout").mockResolvedValue({
      api_version: "1",
      document_revision: 1,
      topology_fingerprint: "sha256:t",
      full_fingerprint: "sha256:f",
      document: makeDoc("doc_wb", 1),
      validation: { issues: [] },
      layouts: [makeLayout("page_main")]
    });
    vi.spyOn(client, "listVersions").mockResolvedValue([]);
    vi.spyOn(client, "listMcpProposals").mockResolvedValue({ api_version: "v1", schema_version: 1, proposals: [] });
    vi.spyOn(client, "listChatMessages").mockResolvedValue([]);

    const viewportCenterRef = { current: null };
    const { result } = renderHook(() => useWorkbenchState(client, viewportCenterRef));

    await waitFor(() => expect(result.current.doc.activeDocId).toBe("doc_wb"));

    act(() => {
      emitSse?.({
        schema_version: 1,
        event: "ai_progress",
        data: { request_id: "req_1", stage: "propose", message: "Working" }
      });
      emitSse?.({
        schema_version: 1,
        event: "external_doc_updated",
        data: { document_id: "doc_wb", revision: 4 }
      });
    });

    await waitFor(() => expect(result.current.ai.aiProgressEvents).toHaveLength(1));
    await waitFor(() => expect(result.current.mcpInbox.externalUpdate?.toRevision).toBe(4));

    act(() => {
      const captured = result.current.conflictRecovery.captureConflict(
        new ApiClientError(409, "APP_REVISION_CONFLICT", "Stale"),
        { source: "canvas_mutation", docId: "doc_wb", expectedRevision: 1 }
      );
      expect(captured).toBe(true);
    });
    expect(result.current.conflictRecovery.conflict?.code).toBe("APP_REVISION_CONFLICT");

    await act(async () => {
      await result.current.conflictRecovery.reloadLatest();
    });
    expect(result.current.conflictRecovery.conflict).toBeNull();
  });

  it("exposes unified limits.ts, governance promptPreset.ts, and AI proposalViewModel.ts", () => {
    expect(MAX_IMPORT_BYTES).toBe(2 * 1024 * 1024);
    expect(MAX_IAC_FILE_BYTES).toBe(512 * 1024);
    expect(ALLOWED_IMPORT_EXTS).toContain(".tf");
    expect(ALLOWED_DRIFT_IAC_EXTS).toContain(".tfvars");
    expect(resolveProtocolLimits({ max_import_bytes: 1024, max_iac_file_bytes: 256 }).maxIacFileBytes).toBe(256);

    expect(WAIVER_DEFAULTS.days).toBe(30);
    expect(createDefaultWaiverDraft("f_1")).toMatchObject({ finding_id: "f_1", days: 30, approved_by: "web_user" });
    const sampleFinding: ArchitectureFinding = {
      finding_id: "f_1",
      rule_id: "SEC-S3-001",
      pillar: "security",
      severity: "high",
      status: "open",
      affected_ids: ["bucket_1"],
      title: "Encrypt bucket",
      rationale: "Unencrypted",
      evidence: [],
      remediation: [{ step: "Enable SSE-KMS" }],
      confidence: "high",
      source_fingerprint: "fp",
      rule_version: "1"
    };
    expect(buildFindingAiPatchPrompt(sampleFinding)).toContain("Fix Well-Architected finding [SEC-S3-001]");
    expect(
      formatProposalChatSummary({
        proposal_id: "p_1",
        document_id: "d_1",
        status: "ready_for_approval",
        rounds_used: 2,
        requires_approval: true,
        committed: false,
        diff: { patch_summary: "Added WAF", added_nodes: ["waf"], added_edges: ["e1"] },
        provenance: { document_id: "d_1", base_document_revision: 1, base_topology_fingerprint: "fp", provider_id: "mock", model_id: "mock-v1" }
      })
    ).toBe("Added WAF (+1n, +1e) · 2r");
  });
});

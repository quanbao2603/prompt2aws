import { afterEach, describe, expect, it, vi } from "vitest";

import { createAiApi } from "./api/services/aiApi";
import { triggerArtifactDownload } from "./api/artifactDownload";
import { ApiClientError, createLocalCanvasApiClient, LocalCanvasApiClient } from "./api/client";
import { createDocumentApi } from "./api/services/documentApi";
import { createGovernanceApi } from "./api/services/governanceApi";
import {
  AI_REQUEST_TIMEOUT_MS,
  CRUD_TIMEOUT_MS,
  DISCOVERY_TIMEOUT_MS,
  HttpTransport,
  LONG_TIMEOUT_MS,
  SIMULATION_TIMEOUT_MS
} from "./api/httpTransport";
import { createWorkbenchApi } from "./api/services/workbenchApi";
import { subscribeSseEvents } from "./api/sseClient";
import { buildPinNodeLayoutPatch, findDropTargetContainer } from "./canvas/layoutAdapter";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("prompt2aws-web thin client & security invariants", () => {
  it("builds a layout-only patch without touching topology", () => {
    const payload = buildPinNodeLayoutPatch(
      "page_main",
      3,
      "sha256:full-fp",
      "cloudfront",
      384.6,
      192.2,
      "drag-99"
    );
    expect(payload.expected_document_revision).toBe(3);
    expect(payload.patch.patch_kind).toBe("layout");
    expect(payload.patch.operations[0]).toEqual({
      op: "pin_node",
      id: "cloudfront",
      position: { x: 385, y: 192 }
    });
  });

  it("attaches X-P2A-Token from memory only, passes AbortSignal, and never touches localStorage", async () => {
    const storageSpy = {
      getItem: vi.fn(),
      setItem: vi.fn(),
      removeItem: vi.fn()
    };
    vi.stubGlobal("localStorage", storageSpy);

    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({ status: "ok", network_state: "local-only" })
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "ephemeral-secret-token");
    const health = await client.getHealth();
    expect(health.network_state).toBe("local-only");
    expect(fetchMock).toHaveBeenCalledWith(
      "http://127.0.0.1:47831/api/v1/health",
      expect.objectContaining({
        signal: expect.any(AbortSignal),
        headers: expect.objectContaining({
          "X-P2A-Token": "ephemeral-secret-token"
        })
      })
    );
    expect(storageSpy.getItem).not.toHaveBeenCalled();
    expect(storageSpy.setItem).not.toHaveBeenCalled();
  });

  it("deduplicates concurrent fetchIconDataUrl requests and serves subsequent calls from bounded LRU cache", async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      text: async () => "<svg xmlns='http://www.w3.org/2000/svg'/>"
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "token-1");
    const [first, second] = await Promise.all([
      client.fetchIconDataUrl("icons/services/compute/aws-lambda.svg"),
      client.fetchIconDataUrl("icons/services/compute/aws-lambda.svg")
    ]);
    expect(first).toBeTruthy();
    expect(second).toBe(first);
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Subsequent call hits cache with zero extra network calls.
    const third = await client.fetchIconDataUrl("icons/services/compute/aws-lambda.svg");
    expect(third).toBe(first);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("calls R15a atomic endpoints (add-element, auto-layout, catalog/metadata) and omits deleted legacy BYOK methods", async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({
        api_version: "1",
        container_allowed_parents: {},
        services: [],
        quick_connect_slugs: [],
        builtin_containers: []
      })
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "token-2");
    await client.getCatalogMetadata();
    await client.addElementAtomic("doc_1", {
      expected_document_revision: 1,
      element_type: "node",
      slug: "aws-lambda"
    });
    await client.autoLayoutAtomic("doc_1", {
      expected_document_revision: 2,
      adopt_visual_containment: true
    });

    expect(fetchMock.mock.calls[0]?.[0]).toBe("http://127.0.0.1:47831/api/v1/catalog/metadata");
    expect(fetchMock.mock.calls[1]?.[0]).toBe(
      "http://127.0.0.1:47831/api/v1/documents/doc_1/commands/add-element"
    );
    expect(fetchMock.mock.calls[2]?.[0]).toBe(
      "http://127.0.0.1:47831/api/v1/documents/doc_1/commands/auto-layout"
    );

    const aiPort = (await client.getAiPort()) as unknown as Record<string, unknown>;
    expect(aiPort.getByokStatus).toBeUndefined();
    expect(aiPort.setByokKey).toBeUndefined();
    expect(aiPort.testByokProvider).toBeUndefined();
    const catalogPort = client.getCatalogPort() as unknown as Record<string, unknown>;
    expect(catalogPort.clearIconCache).toBeUndefined();
    await expect(
      (client as unknown as Record<string, () => Promise<unknown>>).getByokStatus()
    ).rejects.toThrow(TypeError);
  });

  it("aligns timeout constants (CRUD=15s, Simulation=30s, Discovery=135s, AI=360s) per WL-1", async () => {
    expect(CRUD_TIMEOUT_MS).toBe(15_000);
    expect(SIMULATION_TIMEOUT_MS).toBe(30_000);
    expect(DISCOVERY_TIMEOUT_MS).toBe(135_000);
    expect(AI_REQUEST_TIMEOUT_MS).toBe(360_000);
    expect(LONG_TIMEOUT_MS).toBe(AI_REQUEST_TIMEOUT_MS);

    const requestJson = vi.fn().mockResolvedValue({});
    const mockTransport = { requestJson };
    const aiApi = createAiApi(mockTransport);
    const workbenchApi = createWorkbenchApi(mockTransport);

    const controller = new AbortController();
    await aiApi.proposeAiEdit("doc_1", "Add WAF", "mock", undefined, { signal: controller.signal });
    await aiApi.generateAiArchitecture("Build VPC", { signal: controller.signal });
    await workbenchApi.runDiscoveryPreview({ target: "mock", region: "us-east-1" });
    await workbenchApi.runSimulation("doc_1", { seed: 42 });

    expect(requestJson.mock.calls[0]?.[1]).toMatchObject({
      timeoutMs: AI_REQUEST_TIMEOUT_MS,
      signal: controller.signal
    });
    expect(requestJson.mock.calls[1]?.[1]).toMatchObject({
      timeoutMs: AI_REQUEST_TIMEOUT_MS,
      signal: controller.signal
    });
    expect(requestJson.mock.calls[2]?.[1]).toMatchObject({
      timeoutMs: DISCOVERY_TIMEOUT_MS
    });
    expect(requestJson.mock.calls[3]?.[1]).toMatchObject({
      timeoutMs: SIMULATION_TIMEOUT_MS
    });
  });

  it("calls getDiscoveryTargets with CRUD_TIMEOUT_MS and forwards aws-live profile/services in runDiscoveryPreview (B4-1B)", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      api_version: "v1",
      targets: [],
      aws_profiles: ["p2a-readonly"],
      credential_source: "shared_credentials_file",
      redacted_status: "ok"
    });
    const workbenchApi = createWorkbenchApi({ requestJson });

    const targets = await workbenchApi.getDiscoveryTargets();
    expect(targets.aws_profiles).toEqual(["p2a-readonly"]);
    expect(requestJson).toHaveBeenNthCalledWith(1, "/api/v1/discovery/targets", {
      timeoutMs: CRUD_TIMEOUT_MS
    });

    await workbenchApi.runDiscoveryPreview({
      target: "aws-live",
      region: "us-west-2",
      profile: "p2a-readonly",
      requestedServices: ["ec2", "s3"],
      ministackEndpoint: "http://127.0.0.1:4566"
    });
    expect(requestJson).toHaveBeenNthCalledWith(2, "/api/v1/discovery/preview", {
      method: "POST",
      timeoutMs: DISCOVERY_TIMEOUT_MS,
      body: JSON.stringify({
        target: "aws-live",
        region: "us-west-2",
        profile: "p2a-readonly",
        ministack_endpoint: "http://127.0.0.1:4566",
        requested_services: ["ec2", "s3"],
        document_id: undefined,
        merge_into_document_id: undefined
      })
    });
  });

  it("forwards clear_api_key and omits api_key on metadata-only saveSessionModel updates (WL-2)", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      model: {
        id: "m_kr_1",
        provider_preset: "OpenAI",
        protocol: "openai",
        model_id: "gpt-4o",
        has_api_key: true,
        storage_mode: "keyring"
      },
      models: []
    });
    const aiApi = createAiApi({ requestJson });

    const saved = await aiApi.saveSessionModel({
      id: "m_kr_1",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4o"
    });
    expect(saved.model.storage_mode).toBe("keyring");
    expect(JSON.parse(String(requestJson.mock.calls[0]?.[1]?.body))).toEqual({
      id: "m_kr_1",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4o"
    });

    await aiApi.saveSessionModel({
      id: "m_kr_1",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4o",
      clear_api_key: true
    });
    expect(JSON.parse(String(requestJson.mock.calls[1]?.[1]?.body))).toEqual({
      id: "m_kr_1",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4o",
      clear_api_key: true
    });
  });

  it("throws REQUEST_TIMEOUT (408) on timer expiry using fake timers", async () => {
    vi.useFakeTimers();
    const fetchMock = vi.fn(
      (_url: string, init?: RequestInit) =>
        new Promise((_resolve, reject) => {
          init?.signal?.addEventListener("abort", () => {
            reject(new DOMException("The operation was aborted.", "AbortError"));
          });
        })
    );
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "token-timeout");
    const pending = transport.requestJson("/api/v1/documents/doc_1/ai/propose", {
      method: "POST",
      timeoutMs: 5_000
    });
    const assertion = expect(pending).rejects.toMatchObject({
      name: "ApiClientError",
      status: 408,
      code: "REQUEST_TIMEOUT"
    } satisfies Partial<ApiClientError>);

    await vi.advanceTimersByTimeAsync(5_000);
    await assertion;
  });

  it("throws REQUEST_CANCELLED (499) on user AbortController abort and distinguishes it from REQUEST_TIMEOUT", async () => {
    vi.useFakeTimers();
    const fetchMock = vi.fn(
      (_url: string, init?: RequestInit) =>
        new Promise((_resolve, reject) => {
          init?.signal?.addEventListener("abort", () => {
            reject(new DOMException("The operation was aborted.", "AbortError"));
          });
        })
    );
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "token-cancel");
    const aiApi = createAiApi(transport);
    const controller = new AbortController();

    const pending = aiApi.proposeAiEdit("doc_1", "Add RDS", "mock", undefined, {
      signal: controller.signal
    });
    const assertion = expect(pending).rejects.toMatchObject({
      name: "ApiClientError",
      status: 499,
      code: "REQUEST_CANCELLED",
      message: "REQUEST_CANCELLED: Request cancelled by user"
    } satisfies Partial<ApiClientError>);

    controller.abort();
    await assertion;

    // Pre-aborted signal fails fast without invoking fetch.
    fetchMock.mockClear();
    const preAborted = new AbortController();
    preAborted.abort();
    await expect(
      aiApi.generateAiArchitecture("Build VPC", { signal: preAborted.signal })
    ).rejects.toMatchObject({
      status: 499,
      code: "REQUEST_CANCELLED"
    });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("posts read-only askAiQuestion with AI_REQUEST_TIMEOUT_MS and supports AbortController cancellation (WL-4)", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      api_version: "1",
      request_id: "ask-1",
      provider_id: "openai",
      model_id: "gpt-4o",
      answer_markdown: "# Architecture\n- ALB routes to ECS",
      prompt_redactions: 0
    });
    const aiApi = createAiApi({ requestJson });
    const controller = new AbortController();

    const res = await aiApi.askAiQuestion("doc/1", "How does traffic flow?", {
      pageId: "page_2",
      selection: { selected_nodes: ["alb"] },
      provider: "openai",
      model: "gpt-4o",
      model_profile_id: "m_1",
      requestId: "ask-1",
      signal: controller.signal
    });

    expect(res.answer_markdown).toContain("ALB routes to ECS");
    expect(requestJson).toHaveBeenCalledWith("/api/v1/documents/doc%2F1/ai/ask", {
      method: "POST",
      timeoutMs: AI_REQUEST_TIMEOUT_MS,
      signal: controller.signal,
      body: JSON.stringify({
        page_id: "page_2",
        question: "How does traffic flow?",
        selected_nodes: ["alb"],
        model_profile_id: "m_1",
        provider: "openai",
        model: "gpt-4o",
        request_id: "ask-1"
      })
    });
  });

  it("picks innermost container via findDropTargetContainer and calls moveNodeParentAtomic (WL-5A)", async () => {
    const containers = [
      { id: "vpc_1", outer_rect: { x: 0, y: 0, w: 500, h: 400 }, depth: 1 },
      { id: "pub_sub", outer_rect: { x: 40, y: 60, w: 220, h: 180 }, depth: 2 }
    ];
    expect(findDropTargetContainer({ x: 80, y: 90, w: 64, h: 64 }, containers)).toBe("pub_sub");
    expect(findDropTargetContainer({ x: 350, y: 120, w: 64, h: 64 }, containers)).toBe("vpc_1");
    expect(findDropTargetContainer({ x: 700, y: 500, w: 64, h: 64 }, containers)).toBeNull();

    const requestJson = vi.fn().mockResolvedValue({ document: {}, layouts: [], summary: {} });
    const docApi = createDocumentApi({ requestJson });
    await docApi.moveNodeParentAtomic("doc 1", {
      expected_document_revision: 4,
      page_id: "page_1",
      node_id: "alb",
      new_parent_id: "pub_sub",
      pin_position: { x: 80, y: 90 },
      request_id: "mv-1"
    });
    expect(requestJson).toHaveBeenCalledWith("/api/v1/documents/doc%201/commands/move-node-parent", {
      method: "POST",
      body: JSON.stringify({
        expected_document_revision: 4,
        page_id: "page_1",
        node_id: "alb",
        new_parent_id: "pub_sub",
        pin_position: { x: 80, y: 90 },
        request_id: "mv-1"
      })
    });
  });

  it("passes region/page_id in pricing GET/POST and calls workspace drift endpoints (WL-5B/5C)", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      pricing: { region: "eu-west-1", line_items: [], unpriced_node_ids: [], total_monthly_usd_min: 0, total_monthly_usd_est: 0, total_monthly_usd_max: 0 },
      files: [{ rel_path: "infra/main.tf", size_bytes: 128, extension: "tf" }],
      outcome: { direction: "iac_to_diagram", written_files: [] }
    });
    const transport = { requestJson };
    const wbApi = createWorkbenchApi(transport);
    const govApi = createGovernanceApi(transport);

    await wbApi.getPricingReport("doc_1", { region: "eu-west-1", pageId: "page_2" });
    expect(requestJson).toHaveBeenNthCalledWith(
      1,
      "/api/v1/documents/doc_1/workbench/pricing?region=eu-west-1&page_id=page_2"
    );

    await wbApi.estimatePricingWhatIf("doc_1", {
      region: "eu-west-1",
      page_id: "page_2",
      overrides: { alb: { sku: "alb.standard", quantity: 2 } }
    });
    expect(requestJson).toHaveBeenNthCalledWith(2, "/api/v1/documents/doc_1/workbench/pricing", {
      method: "POST",
      timeoutMs: CRUD_TIMEOUT_MS,
      body: JSON.stringify({
        region: "eu-west-1",
        page_id: "page_2",
        overrides: { alb: { sku: "alb.standard", quantity: 2 } }
      })
    });

    const files = await govApi.listWorkspaceIacFiles();
    expect(files).toHaveLength(1);
    expect(requestJson).toHaveBeenNthCalledWith(3, "/api/v1/workspace/iac-files");

    await govApi.compareDriftPath("doc_1", { rel_path: "infra/main.tf", source_kind: "terraform", policy: "manual_approval_merge" });
    expect(requestJson).toHaveBeenNthCalledWith(4, "/api/v1/documents/doc_1/drift/compare-path", {
      method: "POST",
      body: JSON.stringify({ rel_path: "infra/main.tf", source_kind: "terraform", policy: "manual_approval_merge" })
    });

    await govApi.applyDriftSync("doc_1", {
      direction: "iac_to_diagram",
      proposal_id: "prop_1",
      expected_document_revision: 2,
      base_topology_fingerprint: "sha256:fp2",
      approval_token: { proposal_id: "prop_1", nonce: "n1" }
    });
    expect(requestJson).toHaveBeenNthCalledWith(5, "/api/v1/documents/doc_1/drift/sync-apply", {
      method: "POST",
      body: JSON.stringify({
        direction: "iac_to_diagram",
        proposal_id: "prop_1",
        expected_document_revision: 2,
        base_topology_fingerprint: "sha256:fp2",
        approval_token: { proposal_id: "prop_1", nonce: "n1" }
      })
    });
  });

  it("forwards spec_mode/max_pages in generateAiArchitecture and formats B7-3 progress stages", async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({
        proposal_id: "prop_spec_1",
        document_id: "doc_spec",
        status: "ready_for_approval",
        rounds_used: 1,
        requires_approval: true,
        committed: false,
        page_layouts: [{ page_id: "page_1", bounds: { x: 0, y: 0, w: 400, h: 300 }, topology_fingerprint: "fp", full_fingerprint: "ffp", containers: {}, nodes: {}, edges: {} }],
        provenance: { document_id: "doc_spec", base_document_revision: 0, base_topology_fingerprint: "", provider_id: "mock", model_id: "mock-v1" }
      })
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "tok");
    const res = await client.generateAiArchitecture("# PRD\nBuild ingress and RDS", {
      provider: "mock",
      documentTitle: "PRD Arch",
      specMode: "multi_page",
      maxPages: 3
    });

    const [, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(fetchMock.mock.calls[0][0]).toBe("http://127.0.0.1:47831/api/v1/documents/generate");
    expect(JSON.parse(String(init.body))).toMatchObject({
      prompt: "# PRD\nBuild ingress and RDS",
      provider: "mock",
      document_title: "PRD Arch",
      spec_mode: "multi_page",
      max_pages: 3
    });
    expect(res.page_layouts).toHaveLength(1);

    const { formatProgressText } = await import("./components/ai/models/providerPresets");
    const base = { request_id: "r1", provider: "mock", round: 1, max_rounds: 3, message: "" };
    expect(formatProgressText({ ...base, stage: "analyzing_spec" })).toContain("Analyzing");
    expect(formatProgressText({ ...base, stage: "decomposing_blueprint" })).toContain("blueprint");
    expect(formatProgressText({ ...base, stage: "synthesizing_page" })).toContain("page topology");
    expect(formatProgressText({ ...base, stage: "auditing_coverage" })).toContain("coverage");
    expect(formatProgressText({ ...base, stage: "synthesizing_page", message: "Synthesizing page 2/3" })).toBe("Synthesizing page 2/3");
  });

  it("calls delete-approval, DELETE /documents/:id, and save-copy with optional title (WLP-2)", async () => {
    const token = {
      token_id: "tok_http_1",
      proposal_id: "delete_doc:doc_1:r4",
      action: "delete_document",
      actor: { kind: "web_user" },
      document_id: "doc_1",
      expected_revision: 4,
      topology_fingerprint: "sha256:fp4",
      expires_at_epoch_secs: 1700000999,
      nonce: "nonce_1",
      signature: "sig_1"
    };
    const requestJson = vi
      .fn()
      .mockResolvedValueOnce({ summary: { id: "doc_1_copy", title: "Copy Title" } })
      .mockResolvedValueOnce({
        api_version: "v1",
        proposal_id: token.proposal_id,
        approval_token: token,
        topology_fingerprint: "sha256:fp4",
        expires_at_epoch_secs: 1700000999
      })
      .mockResolvedValueOnce({
        api_version: "v1",
        deleted: {
          id: "doc_1",
          title: "Doc 1",
          document_revision: 4,
          topology_fingerprint: "sha256:fp4",
          full_fingerprint: "sha256:full4"
        }
      });

    const docApi = createDocumentApi({ requestJson });

    await docApi.saveCopy("doc_1", "Copy Title");
    expect(requestJson).toHaveBeenNthCalledWith(1, "/api/v1/documents/doc_1/save-copy", {
      method: "POST",
      body: JSON.stringify({ title: "Copy Title" })
    });

    const approval = await docApi.requestDeleteApproval("doc_1", 4);
    expect(requestJson).toHaveBeenNthCalledWith(2, "/api/v1/documents/doc_1/delete-approval", {
      method: "POST",
      body: JSON.stringify({ expected_document_revision: 4 })
    });

    const delRes = await docApi.deleteDocument("doc_1", 4, approval.approval_token);
    expect(delRes.deleted.id).toBe("doc_1");
    expect(requestJson).toHaveBeenNthCalledWith(3, "/api/v1/documents/doc_1", {
      method: "DELETE",
      body: JSON.stringify({
        expected_document_revision: 4,
        approval_token: token
      })
    });
  });

  it("calls MCP proposal list/preview/decide endpoints and forwards WAL SSE events cleanly (WLP-3)", async () => {
    const requestJson = vi.fn().mockResolvedValue({});
    const wbApi = createWorkbenchApi({ requestJson });

    await wbApi.listMcpProposals("doc_1");
    expect(requestJson).toHaveBeenNthCalledWith(1, "/api/v1/documents/doc_1/mcp-proposals", {
      timeoutMs: CRUD_TIMEOUT_MS
    });

    await wbApi.previewMcpProposal("doc_1", "prop_1");
    expect(requestJson).toHaveBeenNthCalledWith(2, "/api/v1/documents/doc_1/mcp-proposals/prop_1/preview", {
      timeoutMs: CRUD_TIMEOUT_MS
    });

    await wbApi.decideMcpProposal("doc_1", "prop_1", {
      decision: "mark_approved",
      expected_document_revision: 2
    });
    expect(requestJson).toHaveBeenNthCalledWith(3, "/api/v1/documents/doc_1/mcp-proposals/prop_1/decide", {
      method: "POST",
      timeoutMs: CRUD_TIMEOUT_MS,
      body: JSON.stringify({ decision: "mark_approved", expected_document_revision: 2 })
    });

    const ssePayloads = [
      'event: external_doc_updated\ndata: {"schema_version":1,"event":"external_doc_updated","data":{"document_id":"doc_1","revision":5}}\n\n',
      'event: mcp_proposals_changed\ndata: {"document_id":"doc_1","pending_count":2}\n\n',
      'data: {"schema_version":1,"event":"mcp_proposal_decided","data":{"document_id":"doc_1","proposal_id":"prop_1","decision":"approve"}}\n\n',
      'event: document_deleted\ndata: {"schema_version":1,"event":"document_deleted","data":{"document_id":"doc_1","revision":5}}\n\n'
    ].join("");
    const encoder = new TextEncoder();
    let pushed = false;
    const stream = new ReadableStream<Uint8Array>({
      pull(controller) {
        if (!pushed) {
          pushed = true;
          controller.enqueue(encoder.encode(ssePayloads));
        } else {
          controller.close();
        }
      }
    });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: true, body: stream }));

    const received: Array<{ event: string; data: Record<string, unknown> }> = [];
    const statusEvents: boolean[] = [];
    const transport = new HttpTransport("http://127.0.0.1:47831", "tok");
    const unsub = subscribeSseEvents(transport, (env) => {
      received.push({ event: env.event, data: env.data });
      if (received.length === 4) {
        queueMicrotask(() => unsub());
      }
    }, {
      onStatusChange: (ok) => statusEvents.push(ok)
    });

    await vi.waitFor(() => expect(received).toHaveLength(4));
    unsub();

    expect(statusEvents[0]).toBe(true);
    expect(received.map((e) => e.event)).toEqual([
      "external_doc_updated",
      "mcp_proposals_changed",
      "mcp_proposal_decided",
      "document_deleted"
    ]);
    expect(received[0].data).toEqual({ document_id: "doc_1", revision: 5 });
    expect(received[1].data).toEqual({ document_id: "doc_1", pending_count: 2 });
  });

  it("exports ZIP bundles via TransportPort.requestArrayBuffer, maps canonical download extensions, and calls importIacPreview (WLP-4)", async () => {
    const zipBytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04]).buffer;
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      arrayBuffer: async () => zipBytes
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-wlp4");
    const docApi = createDocumentApi(transport);
    const blob = await docApi.exportBundle("doc_multi", {
      format: "svg_zip",
      theme: "light",
      scale: 1.0
    });
    expect(blob).toBeInstanceOf(Blob);
    expect(blob.type).toBe("application/zip");
    expect(blob.size).toBe(4);
    expect(fetchMock).toHaveBeenCalledWith(
      "http://127.0.0.1:47831/api/v1/documents/doc_multi/export-bundle",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({
          format: "svg_zip",
          theme: "aws_official",
          scale: 1.0,
          strict_aws: false
        })
      })
    );

    // Non-OK binary response throws typed ApiClientError
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue({
        ok: false,
        status: 422,
        statusText: "Unprocessable Entity",
        json: async () => ({ code: "VALIDATION_BLOCKED", message: "cannot export zip" })
      })
    );
    await expect(docApi.exportBundle("doc_multi")).rejects.toMatchObject({
      status: 422,
      code: "VALIDATION_BLOCKED"
    });

    // Artifact extension mapping for yaml, json, drawio_multipage
    const createObjectURL = vi.fn().mockReturnValue("blob:mock-url");
    const revokeObjectURL = vi.fn();
    vi.stubGlobal("URL", { createObjectURL, revokeObjectURL });
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
    const appendSpy = vi.spyOn(document.body, "appendChild");

    triggerArtifactDownload("my_arch", {
      api_version: "v1",
      format: "yaml",
      mime_type: "application/yaml",
      fidelity: "canonical",
      warnings: [],
      content: { encoding: "utf-8", data: "schema_version: 1\n" }
    });
    triggerArtifactDownload("my_arch", {
      api_version: "v1",
      format: "json",
      mime_type: "application/json",
      fidelity: "canonical",
      warnings: [],
      content: { encoding: "utf-8", data: "{}" }
    });
    triggerArtifactDownload("my_arch", {
      api_version: "v1",
      format: "drawio_multipage",
      mime_type: "application/xml",
      fidelity: "lossy",
      warnings: [],
      content: { encoding: "utf-8", data: "<mxfile/>" }
    });

    const downloads = appendSpy.mock.calls.map(([el]) => (el as HTMLAnchorElement).download);
    expect(downloads).toEqual(["my_arch.p2a.yaml", "my_arch.p2a.json", "my_arch.drawio"]);
    expect(clickSpy).toHaveBeenCalledTimes(3);

    // Governance importIacPreview
    const requestJson = vi.fn().mockResolvedValue({
      api_version: "v1",
      requires_approval: true,
      preview: { source_kind: "terraform", document: { meta: { id: "d1", title: "T" }, pages: [] } },
      page_layouts: [],
      layout_unavailable_reason: "Validation blocked layout"
    });
    const govApi = createGovernanceApi({ requestJson });
    const iacRes = await govApi.importIacPreview({
      source_kind: "terraform",
      source_id: "main",
      content: 'resource "aws_vpc" "v" {}'
    });
    expect(iacRes.layout_unavailable_reason).toBe("Validation blocked layout");
    expect(requestJson).toHaveBeenCalledWith("/api/v1/import/iac-preview", {
      method: "POST",
      body: JSON.stringify({
        source_kind: "terraform",
        source_id: "main",
        content: 'resource "aws_vpc" "v" {}'
      })
    });
  });

  it("supports getSessionByokStatus, setSessionByok, and deleteSessionByok on HTTP transport (R17-A2)", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      api_version: "v1",
      providers: {
        openai: false,
        gemini: false,
        bedrock: false,
        openai_compatible: false,
        anthropic_compatible: false,
        ollama: true,
        mock: true
      },
      openai_compatible_base_url: null,
      storage_mode: "memory",
      session_storage_mode: "memory"
    });
    const aiApi = createAiApi({ requestJson });

    await aiApi.getSessionByokStatus();
    await aiApi.setSessionByok("openai", "sk-session-test");
    await aiApi.deleteSessionByok("openai");

    expect(requestJson).toHaveBeenNthCalledWith(1, "/api/v1/session/byok");
    expect(requestJson).toHaveBeenNthCalledWith(
      2,
      "/api/v1/session/byok",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({ provider: "openai", api_key: "sk-session-test" })
      })
    );
    expect(requestJson).toHaveBeenNthCalledWith(3, "/api/v1/session/byok/openai", {
      method: "DELETE"
    });
  });

  it("injects segregated { json, binary, events } transports into LocalCanvasApiClient without HttpTransport and exposes lazy domain port getters (S1-4)", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);

    const requestJson = vi.fn().mockResolvedValue({ status: "ok", network_state: "local-only", models: [] });
    const requestArrayBuffer = vi.fn().mockResolvedValue(new Uint8Array([0x50, 0x4b]).buffer);
    const unsubSpy = vi.fn();
    const subscribeEvents = vi.fn(() => unsubSpy);
    const fetchIconDataUrl = vi.fn().mockResolvedValue("data:image/svg+xml;utf8,<svg/>");

    const client = new LocalCanvasApiClient({
      json: { requestJson },
      binary: { requestArrayBuffer },
      events: { subscribeEvents },
      icons: { fetchIconDataUrl }
    });

    await client.getHealth();
    expect(requestJson).toHaveBeenCalledWith("/api/v1/health");

    const blob = await client.exportBundle("doc_inj", { format: "svg_zip" });
    expect(blob).toBeInstanceOf(Blob);
    expect(requestArrayBuffer).toHaveBeenNthCalledWith(
      1,
      "/api/v1/documents/doc_inj/export-bundle",
      expect.objectContaining({ method: "POST" })
    );

    const iacZip = await client.downloadIacBundleZip("doc_inj", "terraform");
    expect(iacZip).toBeInstanceOf(Blob);
    expect(requestArrayBuffer).toHaveBeenNthCalledWith(
      2,
      "/api/v1/documents/doc_inj/iac/bundle.zip",
      expect.objectContaining({ timeoutMs: DISCOVERY_TIMEOUT_MS })
    );

    const unsub = client.subscribeEvents(vi.fn());
    expect(subscribeEvents).toHaveBeenCalledTimes(1);
    unsub();
    expect(unsubSpy).toHaveBeenCalledTimes(1);

    expect(await client.fetchIconDataUrl("icons/s3.svg")).toBe("data:image/svg+xml;utf8,<svg/>");

    // Lazy domain port getters memoize each port instance without hitting fetch.
    const [aiA, aiB, docWrite, gov, wb, doc] = await Promise.all([
      client.getAiPort(),
      client.getAiPort(),
      client.getDocumentWritePort(),
      client.getGovernancePort(),
      client.getWorkbenchPort(),
      client.getDocumentPort()
    ]);
    expect(aiA).toBe(aiB);
    expect(typeof docWrite.exportBundle).toBe("function");
    expect(typeof gov.listWorkspaceWaivers).toBe("function");
    expect(typeof wb.downloadIacBundleZip).toBe("function");
    expect(typeof doc.getHealth).toBe("function");
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("throws typed ApiClientError(501, TRANSPORT_BINARY_UNSUPPORTED) consistently across documentWriteApi and workbenchApi when binary transport is absent (S1-4)", async () => {
    const requestJson = vi.fn();
    const docApi = createDocumentApi({ requestJson });
    const wbApi = createWorkbenchApi({ requestJson });
    const clientNoBinary = createLocalCanvasApiClient({
      json: { requestJson },
      events: { subscribeEvents: vi.fn(() => () => undefined) }
    });

    for (const call of [
      () => docApi.exportBundle("doc_1"),
      () => wbApi.downloadIacBundleZip("doc_1"),
      () => clientNoBinary.exportBundle("doc_1"),
      () => clientNoBinary.downloadIacBundleZip("doc_1")
    ]) {
      await expect(call()).rejects.toMatchObject({
        name: "ApiClientError",
        status: 501,
        code: "TRANSPORT_BINARY_UNSUPPORTED"
      } satisfies Partial<ApiClientError>);
    }
  });
});

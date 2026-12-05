import { afterEach, describe, expect, it, vi } from "vitest";

import { LocalCanvasApiClient } from "./api/client";
import { buildPinNodeLayoutPatch } from "./canvas/layoutAdapter";

afterEach(() => {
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

    const raw = client as unknown as Record<string, unknown>;
    expect(raw.getByokStatus).toBeUndefined();
    expect(raw.setByokKey).toBeUndefined();
    expect(raw.testByokProvider).toBeUndefined();
    expect(raw.clearIconCache).toBeUndefined();
  });
});

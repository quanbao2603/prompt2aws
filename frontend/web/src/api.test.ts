import { describe, expect, it, vi } from "vitest";
import { buildPinNodeLayoutPatch, LocalCanvasApiClient } from "./api";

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

  it("attaches X-P2A-Token from memory only and never touches localStorage", async () => {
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
        headers: expect.objectContaining({
          "X-P2A-Token": "ephemeral-secret-token"
        })
      })
    );
    expect(storageSpy.getItem).not.toHaveBeenCalled();
    expect(storageSpy.setItem).not.toHaveBeenCalled();
    vi.unstubAllGlobals();
  });
});

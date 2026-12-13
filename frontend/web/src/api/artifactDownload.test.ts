import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { DocumentApiPort } from "./client";
import type { ExportArtifactResponse } from "./types";
import { execExportArtifact, resolveArtifactExtension, triggerArtifactDownload } from "./artifactDownload";

const drawioArtifact: ExportArtifactResponse = {
  api_version: "v1",
  format: "drawio",
  mime_type: "application/xml",
  fidelity: "lossy",
  warnings: [],
  content: { encoding: "utf-8", data: "<mxfile/>" }
};

let appendSpy: { mock: { calls: unknown[][] } };

function downloadedNames(): string[] {
  return appendSpy.mock.calls.map((args) => (args[0] as HTMLAnchorElement).download);
}

beforeEach(() => {
  vi.stubGlobal("URL", { createObjectURL: vi.fn().mockReturnValue("blob:mock"), revokeObjectURL: vi.fn() });
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
  appendSpy = vi.spyOn(document.body, "appendChild");
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("triggerArtifactDownload filename override (P1-2)", () => {
  it("uses drawio.xml override when provided", () => {
    const name = triggerArtifactDownload("my_arch", drawioArtifact, "drawio.xml");
    expect(name).toBe("my_arch.drawio.xml");
    expect(downloadedNames()).toEqual(["my_arch.drawio.xml"]);
  });

  it("falls back to EXPORT_EXT_MAP without override", () => {
    expect(triggerArtifactDownload("my_arch", drawioArtifact)).toBe("my_arch.drawio");
    expect(triggerArtifactDownload("my_arch", { ...drawioArtifact, format: "drawio_multipage" }, "drawio.xml")).toBe(
      "my_arch.drawio.xml"
    );
  });

  it("rejects non-allowlisted / path-traversal overrides", () => {
    expect(resolveArtifactExtension("drawio", "xml")).toBe("xml");
    expect(resolveArtifactExtension("drawio", "../evil.xml")).toBe("drawio");
    expect(resolveArtifactExtension("drawio", "drawio.xml/../x")).toBe("drawio");
    expect(resolveArtifactExtension("drawio", "exe")).toBe("drawio");
    expect(resolveArtifactExtension("svg", "")).toBe("svg");
  });

  it("execExportArtifact reports the overridden filename in the summary", async () => {
    const exportArtifact = vi.fn().mockResolvedValue(drawioArtifact);
    const api = { exportArtifact } as unknown as DocumentApiPort;
    const msg = await execExportArtifact(api, "doc1", "drawio", "light", 1, "page_a", "drawio.xml");
    expect(exportArtifact).toHaveBeenCalledWith("doc1", "drawio", { theme: "light", scale: 1, pageId: "page_a" });
    expect(msg).toContain("doc1.drawio.xml");
    expect(downloadedNames()).toEqual(["doc1.drawio.xml"]);
  });
});

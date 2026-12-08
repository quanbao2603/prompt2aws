import { describe, expect, it, vi } from "vitest";

import type { LocalCanvasApiPort } from "../api/client";
import type { ArchitectureDocument, DocumentSummary } from "../api/types";
import { execApproveDiscoveredDoc } from "./documentMutationActions";

describe("execApproveDiscoveredDoc (F-R17-01)", () => {
  it("bumps document_revision and passes expected_document_revision + approveDestructive when replacing existing doc", async () => {
    const saveDocument = vi.fn().mockResolvedValue({
      document: {
        id: "disc_existing",
        title: "Updated Discovery",
        document_revision: 4,
        topology_fingerprint: "fp-new",
        full_fingerprint: "ffp-new"
      },
      version: {
        version_id: "ver_4",
        document_revision: 4,
        actor: "web-user",
        summary: "Approved AWS discovery preview",
        created_at_epoch_secs: 1700000100
      }
    });
    const api = { saveDocument } as unknown as LocalCanvasApiPort;
    const doc: ArchitectureDocument = {
      schema_version: 1,
      document_revision: 0,
      meta: { id: "disc_existing", title: "Updated Discovery" },
      pages: [
        {
          id: "page_main",
          name: "Main",
          topology: { containers: [], nodes: [], edges: [] }
        }
      ]
    };
    const existingList: DocumentSummary[] = [
      {
        id: "disc_existing",
        title: "Old Discovery",
        document_revision: 3,
        topology_fingerprint: "fp-old",
        full_fingerprint: "ffp-old"
      }
    ];
    const refreshAll = vi.fn().mockResolvedValue(undefined);
    const onSwitchTab = vi.fn();
    const showInfo = vi.fn();

    await execApproveDiscoveredDoc(api, doc, existingList, refreshAll, onSwitchTab, showInfo);

    expect(saveDocument).toHaveBeenCalledWith(
      expect.objectContaining({
        document_revision: 4,
        meta: expect.objectContaining({ id: "disc_existing" })
      }),
      3,
      "Approved AWS discovery preview",
      { approveDestructive: true }
    );
    expect(refreshAll).toHaveBeenCalledWith("disc_existing");
    expect(onSwitchTab).toHaveBeenCalledWith("canvas");
  });
});

import { describe, expect, it, vi } from "vitest";

import type { ArchitectureDocument, DocumentSummary } from "../../api/types";
import { execApproveDiscoveredDoc, execRenameDocument } from "./documentMutationActions";

describe("execApproveDiscoveredDoc & execRenameDocument CAS revision ownership (F-R17-01, S0-7)", () => {
  it("passes expected_document_revision + approveDestructive without pre-incrementing document_revision on client", async () => {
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

    await execApproveDiscoveredDoc({ saveDocument }, doc, existingList, refreshAll, onSwitchTab, showInfo);

    expect(saveDocument).toHaveBeenCalledWith(
      expect.objectContaining({
        document_revision: 0,
        meta: expect.objectContaining({ id: "disc_existing" })
      }),
      3,
      "Approved AWS discovery preview",
      { approveDestructive: true }
    );
    expect(refreshAll).toHaveBeenCalledWith("disc_existing");
    expect(onSwitchTab).toHaveBeenCalledWith("canvas");
  });

  it("execRenameDocument sends expected_revision without client-side document_revision + 1 and applies backend revision", async () => {
    const sourceDoc: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 3,
      meta: { id: "doc_rename", title: "Old Name" },
      pages: [
        {
          id: "page_main",
          name: "Main",
          topology: { containers: [], nodes: [], edges: [] }
        }
      ]
    };
    const saveDocument = vi.fn().mockResolvedValue({
      document: {
        id: "doc_rename",
        title: "New Name",
        document_revision: 4,
        topology_fingerprint: "fp-1",
        full_fingerprint: "ffp-2"
      },
      version: {
        version_id: "ver_4",
        document_revision: 4,
        actor: "web-user",
        summary: 'Renamed canvas to "New Name"',
        created_at_epoch_secs: 1700000200
      }
    });
    const listVersions = vi.fn().mockResolvedValue([]);
    const setDocuments = vi.fn();
    const commitDocState = vi.fn();
    const showInfo = vi.fn();

    const getDocument = vi.fn();
    const ctx = {
      api: { getDocument, saveDocument, listVersions },
      latestDocRef: {
        current: {
          docId: "doc_rename",
          doc: sourceDoc,
          revision: 3,
          topoFp: "fp-1",
          fullFp: "ffp-1",
          pageId: "page_main",
          layout: null
        }
      },
      commitDocState,
      setDocuments,
      setVersions: vi.fn(),
      showInfo
    };

    await execRenameDocument(ctx, "doc_rename", "New Name");

    expect(saveDocument).toHaveBeenCalledWith(
      expect.objectContaining({
        document_revision: 3,
        meta: expect.objectContaining({ id: "doc_rename", title: "New Name" })
      }),
      3,
      'Renamed canvas to "New Name"'
    );
    expect(commitDocState).toHaveBeenCalledWith(
      "doc_rename",
      expect.objectContaining({ document_revision: 4 }),
      4,
      "fp-1",
      "ffp-2",
      null,
      { summary: expect.objectContaining({ document_revision: 4 }) }
    );
  });
});

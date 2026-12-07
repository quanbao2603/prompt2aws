import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { LocalCanvasApiPort } from "../api/client";
import { useMcpInbox } from "./useMcpInbox";
import type { LatestDocSnapshot } from "./useWorkspaceDocs";

function makeApiStub(): LocalCanvasApiPort {
  return {
    listMcpProposals: vi.fn().mockResolvedValue({ api_version: "v1", schema_version: 1, proposals: [] }),
    previewMcpProposal: vi.fn(),
    decideMcpProposal: vi.fn()
  } as unknown as LocalCanvasApiPort;
}

describe("useMcpInbox external_doc_updated defense-in-depth", () => {
  it("keeps externalUpdate when toRevision > activeRevision and clears automatically once activeRevision catches up", async () => {
    const api = makeApiStub();
    const latestDocRef = {
      current: {
        docId: "doc_1",
        revision: 1,
        topoFp: "fp1",
        fullFp: "ffp1",
        pageId: "page_main",
        doc: null,
        layout: null
      } satisfies LatestDocSnapshot
    };

    const { result, rerender } = renderHook(
      ({ activeDocId, activeRevision }: { activeDocId: string; activeRevision: number }) =>
        useMcpInbox({
          api,
          activeDocId,
          activeRevision,
          activePageId: "page_main",
          fallbackLayout: null,
          busy: false,
          latestDocRef,
          setRedoStack: vi.fn(),
          refreshAll: vi.fn().mockResolvedValue(undefined),
          triggerFit: vi.fn(),
          setActiveTab: vi.fn(),
          setBusy: vi.fn(),
          showInfo: vi.fn(),
          showError: vi.fn(),
          onClearOtherPreviews: vi.fn()
        }),
      { initialProps: { activeDocId: "doc_1", activeRevision: 1 } }
    );

    await waitFor(() => expect(api.listMcpProposals).toHaveBeenCalledWith("doc_1"));

    // External update to r3 arrives while local canvas is at r1 -> banner is shown.
    act(() => {
      result.current.handleSseEvent({
        schema_version: 1,
        event: "external_doc_updated",
        data: { document_id: "doc_1", revision: 3 }
      });
    });
    expect(result.current.externalUpdate).toEqual({
      docId: "doc_1",
      fromRevision: 1,
      toRevision: 3
    });

    // Local revision moves to r2 (< 3) -> banner still remains.
    latestDocRef.current = { ...latestDocRef.current, revision: 2 };
    rerender({ activeDocId: "doc_1", activeRevision: 2 });
    expect(result.current.externalUpdate).toEqual({
      docId: "doc_1",
      fromRevision: 1,
      toRevision: 3
    });

    // Local revision catches up to r3 (>= 3) -> stale banner clears automatically.
    latestDocRef.current = { ...latestDocRef.current, revision: 3 };
    rerender({ activeDocId: "doc_1", activeRevision: 3 });
    await waitFor(() => expect(result.current.externalUpdate).toBeNull());
  });
});

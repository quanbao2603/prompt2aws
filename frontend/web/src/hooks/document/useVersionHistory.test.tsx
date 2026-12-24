import { act, fireEvent, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { LocalCanvasApiClient } from "../../api/client";
import type { ArchitectureDocument, HistoryCursorDto } from "../../api/types";
import { useVersionHistory } from "./useVersionHistory";
import type { LatestDocSnapshot } from "./useWorkspaceDocs";

const DOC: ArchitectureDocument = {
  schema_version: 1,
  document_revision: 3,
  meta: { id: "doc_hist", title: "History Doc" },
  pages: [{ id: "page_main", name: "Main", topology: { containers: [], nodes: [], edges: [] } }]
};

describe("useVersionHistory (Rust-owned logical undo/redo via history_cursor)", () => {
  it("drives canUndo/canRedo from history_cursor and calls api.undoDocument / api.redoDocument without versions[1] heuristic", async () => {
    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "tok");
    const restoreSpy = vi.spyOn(client, "restoreVersion");
    const undoSpy = vi.spyOn(client, "undoDocument").mockResolvedValue({
      document: { ...DOC, document_revision: 4 },
      summary: { id: "doc_hist", title: "History Doc", document_revision: 4, topology_fingerprint: "t", full_fingerprint: "f" },
      target_version_id: "v2",
      target_version_revision: 2,
      history_cursor: { current_version_id: "v2", can_undo: true, can_redo: true, redo_count: 1 }
    });
    const redoSpy = vi.spyOn(client, "redoDocument").mockResolvedValue({
      document: { ...DOC, document_revision: 5 },
      summary: { id: "doc_hist", title: "History Doc", document_revision: 5, topology_fingerprint: "t", full_fingerprint: "f" },
      target_version_id: "v3",
      target_version_revision: 3,
      history_cursor: { current_version_id: "v3", can_undo: true, can_redo: false, redo_count: 0 }
    });

    const latestDocRef = {
      current: {
        docId: "doc_hist",
        revision: 3,
        topoFp: "t",
        fullFp: "f",
        pageId: "page_main",
        doc: DOC,
        layout: null
      } satisfies LatestDocSnapshot
    };
    const setHistoryCursor = vi.fn();
    const refreshAll = vi.fn().mockResolvedValue(undefined);

    const initialCursor: HistoryCursorDto = {
      current_version_id: "v3",
      can_undo: true,
      can_redo: true,
      redo_count: 1
    };

    const { result, rerender } = renderHook(
      ({ cursor }: { cursor: HistoryCursorDto | null }) =>
        useVersionHistory({
          api: client,
          historyCursor: cursor,
          setHistoryCursor,
          latestDocRef,
          enqueueWrite: (task) => task(),
          refreshAll,
          triggerFit: vi.fn(),
          setBusy: vi.fn(),
          showInfo: vi.fn(),
          showError: vi.fn()
        }),
      { initialProps: { cursor: initialCursor as HistoryCursorDto | null } }
    );

    expect(result.current.canUndo).toBe(true);
    expect(result.current.canRedo).toBe(true);

    act(() => {
      result.current.handleUndo();
    });
    await waitFor(() => expect(undoSpy).toHaveBeenCalledWith("doc_hist", 3));
    expect(restoreSpy).not.toHaveBeenCalled();
    expect(setHistoryCursor).toHaveBeenCalledWith({
      current_version_id: "v2",
      can_undo: true,
      can_redo: true,
      redo_count: 1
    });

    latestDocRef.current.revision = 4;
    act(() => {
      fireEvent.keyDown(window, { key: "z", ctrlKey: true, shiftKey: true });
    });
    expect(redoSpy).not.toHaveBeenCalled();

    act(() => {
      fireEvent.keyDown(window, { key: "y", ctrlKey: true });
    });
    await waitFor(() => expect(redoSpy).toHaveBeenCalledWith("doc_hist", 4));
    expect(restoreSpy).not.toHaveBeenCalled();

    rerender({ cursor: { current_version_id: "v1", can_undo: false, can_redo: false, redo_count: 0 } });
    expect(result.current.canUndo).toBe(false);
    expect(result.current.canRedo).toBe(false);

    act(() => {
      fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    });
    expect(undoSpy).toHaveBeenCalledTimes(1);
  });
});

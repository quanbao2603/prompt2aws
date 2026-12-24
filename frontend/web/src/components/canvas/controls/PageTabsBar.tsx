import React, { useEffect, useRef, useState } from "react";

import type { ArchitecturePage } from "../../../api/types";
import { IcoCheck, IcoPencil, IcoPlus, IcoX } from "../../SvgIcon";

export interface PageTabsBarProps {
  pages: ArchitecturePage[];
  activePageId: string;
  busy?: boolean;
  onSelectPage: (pageId: string) => void;
  onAddPage: (name: string) => void;
  onRenamePage: (pageId: string, name: string) => void;
  onDeletePage: (pageId: string, approved: boolean) => void;
}

function nextDefaultPageName(pages: ArchitecturePage[]): string {
  const existing = new Set(pages.map((p) => p.name.trim().toLowerCase()));
  let idx = pages.length + 1;
  while (existing.has(`page ${idx}`)) idx += 1;
  return `Page ${idx}`;
}

export const PageTabsBar: React.FC<PageTabsBarProps> = ({
  pages,
  activePageId,
  busy = false,
  onSelectPage,
  onAddPage,
  onRenamePage,
  onDeletePage
}) => {
  const [editingPageId, setEditingPageId] = useState<string | null>(null);
  const [draftName, setDraftName] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const closingRef = useRef(false);
  const pendingAddPrevIdsRef = useRef<Set<string> | null>(null);
  const addSawBusyRef = useRef(false);

  const startRename = (page: ArchitecturePage) => {
    setConfirmDeleteId(null);
    closingRef.current = false;
    setEditingPageId(page.id);
    setDraftName(page.name);
  };

  const cancelRename = () => {
    closingRef.current = true;
    setEditingPageId(null);
  };

  const commitRename = (page: ArchitecturePage) => {
    if (closingRef.current) return;
    closingRef.current = true;
    const trimmed = draftName.trim();
    setEditingPageId(null);
    if (trimmed && trimmed !== page.name.trim()) {
      onRenamePage(page.id, trimmed);
    }
  };

  useEffect(() => {
    if (!pendingAddPrevIdsRef.current) return;
    if (busy) {
      addSawBusyRef.current = true;
      return;
    }
    const added = pages.find((p) => !pendingAddPrevIdsRef.current?.has(p.id));
    if (added) {
      pendingAddPrevIdsRef.current = null;
      addSawBusyRef.current = false;
      startRename(added);
    } else if (addSawBusyRef.current) {
      pendingAddPrevIdsRef.current = null;
      addSawBusyRef.current = false;
    }
  }, [pages, busy]);

  const confirmPage = confirmDeleteId ? pages.find((p) => p.id === confirmDeleteId) ?? null : null;

  return (
    <div
      role="tablist"
      aria-label="Diagram pages"
      data-testid="page-tabs-bar"
      className="p2a-panel flex h-8 shrink-0 items-center gap-1 overflow-x-auto border-t px-2 text-xs"
    >
      {pages.map((page) => {
        const isActive = page.id === activePageId;
        const isEditing = editingPageId === page.id;
        const canDelete = pages.length > 1;
        const isNonEmpty =
          (page.topology?.containers?.length ?? 0) +
            (page.topology?.nodes?.length ?? 0) +
            (page.topology?.edges?.length ?? 0) >
          0;

        return (
          <div
            key={page.id}
            role={isEditing ? "tab" : undefined}
            aria-selected={isEditing ? isActive : undefined}
            data-testid={isEditing ? `page-tab-${page.id}` : undefined}
            className={`p2a-tr group flex h-6 shrink-0 items-center gap-1 rounded-md border px-2 ${
              isActive
                ? "p2a-b-aws p2a-acc font-semibold p2a-txt"
                : "border-transparent p2a-sub p2a-hov p2a-htxt"
            }`}
          >
            {isEditing ? (
              <>
                <input
                  type="text"
                  autoFocus
                  maxLength={64}
                  aria-label={`Rename ${page.name}`}
                  data-testid={`page-rename-input-${page.id}`}
                  value={draftName}
                  onFocus={(e) => e.currentTarget.select()}
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) => setDraftName(e.target.value)}
                  onBlur={() => commitRename(page)}
                  onKeyDown={(e) => {
                    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
                      commitRename(page);
                      return;
                    }
                    e.stopPropagation();
                    if (e.key === "Enter") {
                      e.preventDefault();
                      commitRename(page);
                    } else if (e.key === "Escape") {
                      e.preventDefault();
                      cancelRename();
                    }
                  }}
                  className="p2a-input h-5 w-28 rounded border px-1 p2a-sm"
                />
                <button
                  type="button"
                  aria-label={`Save name for ${page.name}`}
                  data-testid={`page-rename-confirm-${page.id}`}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={(e) => {
                    e.stopPropagation();
                    commitRename(page);
                  }}
                  title="Save page name"
                  className="inline-flex h-4 w-4 items-center justify-center rounded p2a-aws p2a-hdng"
                >
                  <IcoCheck className="h-2.5 w-2.5" />
                </button>
                <button
                  type="button"
                  aria-label="Cancel rename"
                  data-testid={`page-rename-cancel-${page.id}`}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    cancelRename();
                  }}
                  onClick={(e) => e.stopPropagation()}
                  title="Cancel rename"
                  className="inline-flex h-4 w-4 items-center justify-center rounded p2a-muted p2a-hdng"
                >
                  <IcoX className="h-2.5 w-2.5" />
                </button>
              </>
            ) : (
              <>
                <button
                  type="button"
                  role="tab"
                  aria-selected={isActive}
                  data-testid={`page-tab-${page.id}`}
                  disabled={busy}
                  onClick={() => {
                    setConfirmDeleteId(null);
                    pendingAddPrevIdsRef.current = null;
                    onSelectPage(page.id);
                  }}
                  onDoubleClick={() => startRename(page)}
                  title="Click to switch, double-click to rename"
                  className="max-w-36 truncate p2a-sm disabled:opacity-40"
                >
                  {page.name}
                </button>
                <button
                  type="button"
                  aria-label={`Rename page ${page.name}`}
                  data-testid={`page-rename-btn-${page.id}`}
                  disabled={busy}
                  onClick={(e) => {
                    e.stopPropagation();
                    startRename(page);
                  }}
                  title={`Rename ${page.name}`}
                  className={`inline-flex h-4 w-4 items-center justify-center rounded p2a-muted p2a-hdng disabled:pointer-events-none disabled:opacity-40 ${
                    isActive ? "opacity-75 hover:opacity-100" : "opacity-45 group-hover:opacity-100"
                  }`}
                >
                  <IcoPencil className="h-2.5 w-2.5" />
                </button>
                <button
                  type="button"
                  aria-label={`Delete page ${page.name}`}
                  data-testid={`page-delete-btn-${page.id}`}
                  disabled={!canDelete || busy}
                  onClick={(e) => {
                    e.stopPropagation();
                    if (!canDelete) return;
                    if (isNonEmpty) {
                      setConfirmDeleteId(page.id);
                    } else {
                      onDeletePage(page.id, false);
                    }
                  }}
                  title={canDelete ? `Delete ${page.name}` : "Cannot delete the last page"}
                  className="inline-flex h-4 w-4 items-center justify-center rounded p2a-muted p2a-hdng disabled:pointer-events-none disabled:opacity-40"
                >
                  <IcoX className="h-2.5 w-2.5" />
                </button>
              </>
            )}
          </div>
        );
      })}

      <button
        type="button"
        aria-label="Add page"
        data-testid="page-add-btn"
        disabled={busy}
        onClick={() => {
          setConfirmDeleteId(null);
          pendingAddPrevIdsRef.current = new Set(pages.map((p) => p.id));
          addSawBusyRef.current = false;
          onAddPage(nextDefaultPageName(pages));
        }}
        title="Add page"
        className="p2a-card inline-flex h-6 shrink-0 items-center gap-1 rounded-md border px-2 p2a-sm font-medium p2a-sub p2a-hb-aws p2a-htxt disabled:opacity-40"
      >
        <IcoPlus className="h-3 w-3" />
        <span>Page</span>
      </button>

      {confirmPage ? (
        <div
          role="alertdialog"
          aria-label="Confirm delete page"
          data-testid="page-delete-confirm"
          className="p2a-badge-danger ml-2 flex shrink-0 items-center gap-1.5 rounded border px-2 py-0.5 p2a-sm"
        >
          <span>Delete &ldquo;{confirmPage.name}&rdquo;?</span>
          <button
            type="button"
            data-testid="page-delete-confirm-yes"
            disabled={busy}
            onClick={() => {
              const pid = confirmPage.id;
              setConfirmDeleteId(null);
              onDeletePage(pid, true);
            }}
            className="rounded bg-red-600 px-1.5 py-0.5 font-semibold text-white hover:bg-red-700"
          >
            Confirm
          </button>
          <button
            type="button"
            onClick={() => setConfirmDeleteId(null)}
            className="p2a-card rounded border px-1.5 py-0.5 p2a-hov"
          >
            Cancel
          </button>
        </div>
      ) : null}
    </div>
  );
};

export default PageTabsBar;

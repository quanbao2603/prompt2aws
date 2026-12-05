import React, { useState } from "react";
import { Plus, X } from "lucide-react";

import type { ArchitecturePage } from "../../api/types";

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

  const commitRename = (page: ArchitecturePage) => {
    const trimmed = draftName.trim();
    setEditingPageId(null);
    if (trimmed && trimmed !== page.name.trim()) {
      onRenamePage(page.id, trimmed);
    }
  };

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
            className={`group flex h-6 shrink-0 items-center gap-1 rounded-md border px-2 transition ${
              isActive
                ? "border-[#FF9900]/70 bg-[var(--p2a-accent-bg)] font-semibold text-[var(--p2a-text)]"
                : "border-transparent text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
            }`}
          >
            {isEditing ? (
              <input
                type="text"
                autoFocus
                aria-label={`Rename ${page.name}`}
                data-testid={`page-rename-input-${page.id}`}
                value={draftName}
                onChange={(e) => setDraftName(e.target.value)}
                onBlur={() => commitRename(page)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    commitRename(page);
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    setEditingPageId(null);
                  }
                }}
                className="p2a-input h-4.5 w-28 rounded border px-1 text-[11px]"
              />
            ) : (
              <button
                type="button"
                role="tab"
                aria-selected={isActive}
                data-testid={`page-tab-${page.id}`}
                disabled={busy}
                onClick={() => {
                  setConfirmDeleteId(null);
                  onSelectPage(page.id);
                }}
                onDoubleClick={() => {
                  setConfirmDeleteId(null);
                  setEditingPageId(page.id);
                  setDraftName(page.name);
                }}
                title="Click to switch page, double-click to rename"
                className="max-w-[140px] truncate text-[11px] disabled:opacity-60"
              >
                {page.name}
              </button>
            )}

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
              className="inline-flex h-4 w-4 items-center justify-center rounded text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-danger-bg)] hover:text-[var(--p2a-danger-text)] disabled:pointer-events-none disabled:opacity-25"
            >
              <X className="h-2.5 w-2.5" />
            </button>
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
          onAddPage(nextDefaultPageName(pages));
        }}
        title="Add a new diagram page"
        className="p2a-card inline-flex h-6 shrink-0 items-center gap-1 rounded-md border px-2 text-[11px] font-medium text-[var(--p2a-text-secondary)] hover:border-[#FF9900] hover:text-[var(--p2a-text)] disabled:opacity-40"
      >
        <Plus className="h-3 w-3" />
        <span>Page</span>
      </button>

      {confirmPage ? (
        <div
          role="alertdialog"
          aria-label="Confirm delete page"
          data-testid="page-delete-confirm"
          className="p2a-badge-danger ml-2 flex shrink-0 items-center gap-1.5 rounded border px-2 py-0.5 text-[11px]"
        >
          <span>Delete &ldquo;{confirmPage.name}&rdquo; and its elements?</span>
          <button
            type="button"
            data-testid="page-delete-confirm-yes"
            disabled={busy}
            onClick={() => {
              const pid = confirmPage.id;
              setConfirmDeleteId(null);
              onDeletePage(pid, true);
            }}
            className="rounded bg-red-600 px-1.5 py-0.2 font-semibold text-white hover:bg-red-700"
          >
            Confirm
          </button>
          <button
            type="button"
            onClick={() => setConfirmDeleteId(null)}
            className="p2a-card rounded border px-1.5 py-0.2 hover:bg-[var(--p2a-surface-hover)]"
          >
            Cancel
          </button>
        </div>
      ) : null}
    </div>
  );
};

export default PageTabsBar;

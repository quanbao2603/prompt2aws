import React, { useEffect, useState } from "react";
import { Check, ChevronDown, FilePlus2, FolderKanban, Pencil, X } from "lucide-react";

import type { DocumentSummary, SampleId } from "../../api/types";

interface DocumentMenuProps {
  documents: DocumentSummary[];
  activeDocId: string;
  activeDocTitle: string;
  revision: number;
  busy: boolean;
  isExampleDoc: boolean;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  onSelectDocument: (id: string) => void;
  onRenameDocument?: (id: string, title: string) => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
  onSaveCopy?: () => void;
  editingDocId: string | null;
  onEditingDocIdChange: (id: string | null) => void;
}

export const DocumentMenu: React.FC<DocumentMenuProps> = ({
  documents,
  activeDocId,
  activeDocTitle,
  revision,
  busy,
  isExampleDoc,
  open,
  onToggle,
  onClose,
  onSelectDocument,
  onRenameDocument,
  onCreateSample,
  onSaveCopy,
  editingDocId,
  onEditingDocIdChange
}) => {
  const [newCanvasName, setNewCanvasName] = useState("");
  const [editingTitle, setEditingTitle] = useState("");

  useEffect(() => {
    if (!open) onEditingDocIdChange(null);
  }, [open, onEditingDocIdChange]);

  const activeProjectDoc = documents.find((doc) => doc.id === activeDocId) ?? null;
  const activeProjectLabel = isExampleDoc
    ? `Example: ${activeDocTitle || activeDocId}`
    : activeProjectDoc
      ? `${activeProjectDoc.title} (r${activeProjectDoc.document_revision})`
      : activeDocTitle
        ? `${activeDocTitle} (r${revision})`
        : "My Canvases (0)";

  const submitNewBlankCanvas = (e: React.FormEvent) => {
    e.preventDefault();
    const title = newCanvasName.trim();
    setNewCanvasName("");
    onClose();
    onCreateSample("blank", title || undefined);
  };

  return (
    <div className="relative min-w-0 shrink">
      <button
        type="button"
        aria-label="Active architecture document"
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={busy}
        onClick={onToggle}
        className="inline-flex h-7 min-w-[130px] max-w-[215px] items-center justify-between gap-1.5 rounded border border-slate-600 bg-slate-800 px-2 text-xs text-white hover:border-slate-500 hover:bg-slate-700/80 focus:border-[#FF9900] focus:outline-none disabled:opacity-50"
      >
        <span className="flex min-w-0 items-center gap-1.5">
          <FolderKanban className="h-3.5 w-3.5 shrink-0 text-[#FF9900]" />
          <span className="truncate font-medium">{activeProjectLabel}</span>
        </span>
        <ChevronDown className="h-3 w-3 shrink-0 text-slate-300" />
      </button>

      {open ? (
        <div className="p2a-panel absolute left-0 z-50 mt-1 w-76 rounded-lg border py-1.5 shadow-xl">
          <div className="flex items-center justify-between px-3 pt-0.5 pb-1">
            <span className="text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]">
              My Canvases
            </span>
            <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--p2a-text-secondary)]">
              {documents.length}
            </span>
          </div>

          <div className="max-h-52 overflow-y-auto px-1">
            {documents.length === 0 ? (
              <p className="px-2 py-2 text-[11px] text-[var(--p2a-text-muted)]">
                No personal canvases yet. Create one below.
              </p>
            ) : (
              documents.map((doc) => {
                const isActive = !isExampleDoc && doc.id === activeDocId;
                const isEditing = editingDocId === doc.id;
                if (isEditing) {
                  return (
                    <form
                      key={doc.id}
                      onSubmit={(e) => {
                        e.preventDefault();
                        const trimmed = editingTitle.trim();
                        onEditingDocIdChange(null);
                        if (trimmed && trimmed !== doc.title.trim()) {
                          onRenameDocument?.(doc.id, trimmed);
                        }
                      }}
                      className="flex items-center gap-1 rounded-md bg-[var(--p2a-surface-hover)] px-1.5 py-1"
                    >
                      <input
                        type="text"
                        autoFocus
                        value={editingTitle}
                        onChange={(e) => setEditingTitle(e.target.value)}
                        aria-label="Rename canvas"
                        className="p2a-input h-6 min-w-0 flex-1 rounded border border-amber-400 px-1.5 text-xs"
                      />
                      <button
                        type="submit"
                        aria-label="Save canvas name"
                        title="Save name"
                        disabled={busy || !editingTitle.trim()}
                        className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded bg-emerald-600 text-white hover:bg-emerald-500 disabled:opacity-40"
                      >
                        <Check className="h-3.5 w-3.5" />
                      </button>
                      <button
                        type="button"
                        aria-label="Cancel rename"
                        title="Cancel"
                        onClick={() => onEditingDocIdChange(null)}
                        className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-active)]"
                      >
                        <X className="h-3.5 w-3.5" />
                      </button>
                    </form>
                  );
                }
                return (
                  <div
                    key={doc.id}
                    className={`group flex w-full items-center gap-1 rounded-md px-1.5 py-1 text-xs transition-colors ${
                      isActive
                        ? "bg-[var(--p2a-accent-bg)] font-semibold text-[var(--p2a-text)]"
                        : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
                    }`}
                  >
                    <button
                      type="button"
                      onClick={() => {
                        onClose();
                        onSelectDocument(doc.id);
                      }}
                      className="flex min-w-0 flex-1 items-center justify-between gap-2 py-0.5 text-left"
                    >
                      <span className="flex min-w-0 items-center gap-1.5">
                        <span className="inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center">
                          {isActive ? <Check className="h-3.5 w-3.5 text-[#FF9900]" /> : null}
                        </span>
                        <span className="truncate">{doc.title}</span>
                      </span>
                      <span className="shrink-0 font-mono text-[10px] text-[var(--p2a-text-muted)]">
                        r{doc.document_revision}
                      </span>
                    </button>
                    {onRenameDocument ? (
                      <button
                        type="button"
                        aria-label={`Rename ${doc.title}`}
                        title="Rename canvas"
                        disabled={busy}
                        onClick={(e) => {
                          e.stopPropagation();
                          onEditingDocIdChange(doc.id);
                          setEditingTitle(doc.title);
                        }}
                        className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-active)] hover:text-[var(--p2a-text)] disabled:opacity-40"
                      >
                        <Pencil className="h-3 w-3" />
                      </button>
                    ) : null}
                  </div>
                );
              })
            )}
          </div>

          {isExampleDoc && onSaveCopy ? (
            <div className="mt-1 border-t border-[var(--p2a-border-subtle)] px-2 pt-1.5">
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  onClose();
                  onSaveCopy();
                }}
                className="p2a-btn-accent flex w-full items-center justify-center gap-1.5 rounded-md border px-2.5 py-1.5 text-[11px] font-semibold hover:opacity-90"
              >
                <FilePlus2 className="h-3.5 w-3.5" />
                <span>Save Current Example to My Canvases</span>
              </button>
            </div>
          ) : null}

          <form
            onSubmit={submitNewBlankCanvas}
            className="mt-1.5 border-t border-[var(--p2a-border)] px-2.5 pt-2 pb-1"
          >
            <label className="mb-1 block text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-success-text)]">
              Create New Canvas
            </label>
            <div className="flex items-center gap-1.5">
              <input
                type="text"
                value={newCanvasName}
                onChange={(e) => setNewCanvasName(e.target.value)}
                placeholder="Canvas name (optional)..."
                aria-label="New canvas name"
                className="p2a-input h-7 min-w-0 flex-1 rounded border px-2 text-xs placeholder:text-[var(--p2a-text-muted)]"
              />
              <button
                type="submit"
                disabled={busy}
                className="inline-flex h-7 shrink-0 items-center gap-1 rounded bg-emerald-600 px-2.5 text-xs font-semibold text-white hover:bg-emerald-500 disabled:opacity-50"
              >
                <FilePlus2 className="h-3.5 w-3.5" />
                <span>New</span>
              </button>
            </div>
          </form>
        </div>
      ) : null}
    </div>
  );
};

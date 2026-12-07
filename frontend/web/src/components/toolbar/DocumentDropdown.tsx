import React, { useState } from "react";
import { Check, Copy, FilePlus2, Pencil, Trash2, X } from "lucide-react";

import type { DocumentSummary, SampleId } from "../../api/types";

interface DocumentDropdownProps {
  documents: DocumentSummary[];
  activeDocId: string;
  busy: boolean;
  isExampleDoc: boolean;
  editingDocId: string | null;
  onEditingDocIdChange: (id: string | null) => void;
  onClose: () => void;
  onSelectDocument: (id: string) => void;
  onRenameDocument?: (id: string, title: string) => void;
  onDuplicateDocument?: (id: string) => void;
  onDeleteDocument?: (id: string, expectedRevision: number) => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
  onSaveCopy?: () => void;
}

export const DocumentDropdown: React.FC<DocumentDropdownProps> = ({
  documents,
  activeDocId,
  busy,
  isExampleDoc,
  editingDocId,
  onEditingDocIdChange,
  onClose,
  onSelectDocument,
  onRenameDocument,
  onDuplicateDocument,
  onDeleteDocument,
  onCreateSample,
  onSaveCopy
}) => {
  const [newCanvasName, setNewCanvasName] = useState("");
  const [editingTitle, setEditingTitle] = useState("");
  const [confirmDeleteDocId, setConfirmDeleteDocId] = useState<string | null>(null);

  const submitNewBlankCanvas = (e: React.FormEvent) => {
    e.preventDefault();
    const title = newCanvasName.trim();
    setNewCanvasName("");
    onClose();
    onCreateSample("blank", title || undefined);
  };

  return (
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
            if (editingDocId === doc.id) {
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
            if (confirmDeleteDocId === doc.id) {
              return (
                <div
                  key={doc.id}
                  role="group"
                  aria-label={`Confirm delete ${doc.title}`}
                  className="my-0.5 flex items-center justify-between gap-1.5 rounded-md border border-[var(--p2a-danger-border)] bg-[var(--p2a-danger-bg)] px-2 py-1 text-xs"
                >
                  <span className="min-w-0 truncate text-[11px] font-medium text-[var(--p2a-danger-text)]">
                    Delete &ldquo;{doc.title}&rdquo;?
                  </span>
                  <div className="flex shrink-0 items-center gap-1">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        setConfirmDeleteDocId(null);
                        onClose();
                        onDeleteDocument?.(doc.id, doc.document_revision);
                      }}
                      className="inline-flex h-6 items-center rounded bg-rose-600 px-2 text-[11px] font-semibold text-white hover:bg-rose-500 disabled:opacity-40"
                    >
                      Confirm Delete
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => setConfirmDeleteDocId(null)}
                      className="inline-flex h-6 items-center rounded px-1.5 text-[11px] text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-active)]"
                    >
                      Cancel
                    </button>
                  </div>
                </div>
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
                      setConfirmDeleteDocId(null);
                      onEditingDocIdChange(doc.id);
                      setEditingTitle(doc.title);
                    }}
                    className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-active)] hover:text-[var(--p2a-text)] disabled:opacity-40"
                  >
                    <Pencil className="h-3 w-3" />
                  </button>
                ) : null}
                {onDuplicateDocument ? (
                  <button
                    type="button"
                    aria-label={`Duplicate ${doc.title}`}
                    title="Duplicate canvas"
                    disabled={busy}
                    onClick={(e) => {
                      e.stopPropagation();
                      setConfirmDeleteDocId(null);
                      onClose();
                      onDuplicateDocument(doc.id);
                    }}
                    className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-active)] hover:text-[var(--p2a-text)] disabled:opacity-40"
                  >
                    <Copy className="h-3 w-3" />
                  </button>
                ) : null}
                {onDeleteDocument ? (
                  <button
                    type="button"
                    aria-label={`Delete ${doc.title}`}
                    title="Delete canvas"
                    disabled={busy}
                    onClick={(e) => {
                      e.stopPropagation();
                      onEditingDocIdChange(null);
                      setConfirmDeleteDocId(doc.id);
                    }}
                    className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-danger-bg)] hover:text-[var(--p2a-danger-text)] disabled:opacity-40"
                  >
                    <Trash2 className="h-3 w-3" />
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
  );
};

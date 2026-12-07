import React, { useState } from "react";

import type { DocumentSummary, SampleId } from "../../api/types";
import { IcoCheck, IcoCopy, IcoPencil, IcoPlus, IcoTrash, IcoX } from "../SvgIcon";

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
    <div className="p2a-panel p2a-sh absolute left-0 z-50 mt-1 w-80 rounded-lg border py-1.5">
      <div className="flex items-center justify-between px-3 pt-0.5 pb-1">
        <span className="p2a-sec-hdr">My Canvases</span>
        <span className="p2a-chip font-mono">{documents.length}</span>
      </div>

      <div className="max-h-52 overflow-y-auto px-1">
        {documents.length === 0 ? (
          <p className="px-2 py-2 p2a-sm p2a-muted">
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
                    if (trimmed && trimmed !== doc.title.trim()) onRenameDocument?.(doc.id, trimmed);
                  }}
                  className="flex items-center gap-1 rounded-md p2a-shov px-1.5 py-1"
                >
                  <input type="text" autoFocus value={editingTitle} onChange={(e) => setEditingTitle(e.target.value)} aria-label="Rename canvas" className="p2a-input h-6 min-w-0 flex-1 rounded border border-amber-400 px-1.5 text-xs" />
                  <button type="submit" aria-label="Save canvas name" title="Save name" disabled={busy || !editingTitle.trim()} className="p2a-btn-emerald h-6 w-6 justify-center p-0">
                    <IcoCheck className="h-3.5 w-3.5" />
                  </button>
                  <button type="button" aria-label="Cancel rename" title="Cancel" onClick={() => onEditingDocIdChange(null)} className="p2a-ibtn h-6 w-6">
                    <IcoX className="h-3.5 w-3.5" />
                  </button>
                </form>
              );
            }
            if (confirmDeleteDocId === doc.id) {
              return (
                <div key={doc.id} role="group" aria-label={`Confirm delete ${doc.title}`} className="p2a-badge-danger p2a-row my-0.5 rounded-md border px-2 py-1 text-xs">
                  <span className="min-w-0 truncate p2a-sm font-medium">Delete &ldquo;{doc.title}&rdquo;?</span>
                  <div className="flex shrink-0 items-center gap-1">
                    <button type="button" disabled={busy} onClick={() => { setConfirmDeleteDocId(null); onClose(); onDeleteDocument?.(doc.id, doc.document_revision); }} className="inline-flex h-6 items-center rounded bg-red-600 px-2 p2a-sm font-semibold text-white hover:bg-red-500 disabled:opacity-40">Confirm Delete</button>
                    <button type="button" disabled={busy} onClick={() => setConfirmDeleteDocId(null)} className="p2a-btn-card h-6 border-0 bg-transparent px-1.5 p2a-sm">Cancel</button>
                  </div>
                </div>
              );
            }
            return (
              <div key={doc.id} className={`p2a-tr group flex w-full items-center gap-1 rounded-md px-1.5 py-1 text-xs ${isActive ? "p2a-acc font-semibold p2a-txt" : "p2a-sub p2a-hov"}`}>
                <button type="button" onClick={() => { onClose(); onSelectDocument(doc.id); }} className="flex min-w-0 flex-1 items-center justify-between gap-2 py-0.5 text-left">
                  <span className="flex min-w-0 items-center gap-1.5">
                    <span className="inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center">{isActive ? <IcoCheck className="h-3.5 w-3.5 p2a-aws" /> : null}</span>
                    <span className="truncate">{doc.title}</span>
                  </span>
                  <span className="p2a-muted shrink-0 font-mono p2a-xs">r{doc.document_revision}</span>
                </button>
                {onRenameDocument ? <button type="button" aria-label={`Rename ${doc.title}`} title="Rename canvas" disabled={busy} onClick={(e) => { e.stopPropagation(); setConfirmDeleteDocId(null); onEditingDocIdChange(doc.id); setEditingTitle(doc.title); }} className="p2a-ibtn"><IcoPencil className="h-3 w-3" /></button> : null}
                {onDuplicateDocument ? <button type="button" aria-label={`Duplicate ${doc.title}`} title="Duplicate canvas" disabled={busy} onClick={(e) => { e.stopPropagation(); setConfirmDeleteDocId(null); onClose(); onDuplicateDocument(doc.id); }} className="p2a-ibtn"><IcoCopy className="h-3 w-3" /></button> : null}
                {onDeleteDocument ? <button type="button" aria-label={`Delete ${doc.title}`} title="Delete canvas" disabled={busy} onClick={(e) => { e.stopPropagation(); onEditingDocIdChange(null); setConfirmDeleteDocId(doc.id); }} className="p2a-ibtn p2a-hdng"><IcoTrash className="h-3 w-3" /></button> : null}
              </div>
            );
          })
        )}
      </div>

      {isExampleDoc && onSaveCopy ? (
        <div className="mt-1 border-t p2a-bdr-s px-2 pt-1.5">
          <button type="button" disabled={busy} onClick={() => { onClose(); onSaveCopy(); }} className="p2a-btn-accent p2a-ib w-full justify-center px-2 py-1.5 p2a-sm hover:opacity-90">
            <IcoPlus className="h-3.5 w-3.5" />
            <span>Save Current Example to My Canvases</span>
          </button>
        </div>
      ) : null}

      <form onSubmit={submitNewBlankCanvas} className="mt-1.5 border-t p2a-bdr px-2 pt-2 pb-1">
        <label className="mb-1 block p2a-xs font-bold uppercase tracking-wider p2a-tok">Create New Canvas</label>
        <div className="flex items-center gap-1.5">
          <input type="text" value={newCanvasName} onChange={(e) => setNewCanvasName(e.target.value)} placeholder="Canvas name (optional)..." aria-label="New canvas name" className="p2a-ctl min-w-0 flex-1" />
          <button type="submit" disabled={busy} className="p2a-btn-emerald h-7 shrink-0"><IcoPlus className="h-3.5 w-3.5" /><span>New</span></button>
        </div>
      </form>
    </div>
  );
};

import React, { Suspense, lazy, useEffect } from "react";
import { ChevronDown, FolderKanban } from "lucide-react";

import type { DocumentSummary, SampleId } from "../../api/types";

const DocumentDropdown = lazy(() =>
  import("./DocumentDropdown").then((m) => ({ default: m.DocumentDropdown }))
);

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
  onDuplicateDocument?: (id: string) => void;
  onDeleteDocument?: (id: string, expectedRevision: number) => void;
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
  onDuplicateDocument,
  onDeleteDocument,
  onCreateSample,
  onSaveCopy,
  editingDocId,
  onEditingDocIdChange
}) => {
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
        <Suspense fallback={null}>
          <DocumentDropdown
            documents={documents}
            activeDocId={activeDocId}
            busy={busy}
            isExampleDoc={isExampleDoc}
            editingDocId={editingDocId}
            onEditingDocIdChange={onEditingDocIdChange}
            onClose={onClose}
            onSelectDocument={onSelectDocument}
            onRenameDocument={onRenameDocument}
            onDuplicateDocument={onDuplicateDocument}
            onDeleteDocument={onDeleteDocument}
            onCreateSample={onCreateSample}
            onSaveCopy={onSaveCopy}
          />
        </Suspense>
      ) : null}
    </div>
  );
};

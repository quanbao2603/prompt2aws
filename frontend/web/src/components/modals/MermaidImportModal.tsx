import React, { useCallback, useEffect, useRef, useState } from "react";

import type { DocumentApiPort } from "../../api/client";
import type { ImportMermaidResponse } from "../../api/types";
import { IcoAlert, IcoCode, IcoRefresh, IcoX } from "../SvgIcon";

interface MermaidImportModalProps {
  open: boolean;
  api: Pick<DocumentApiPort, "importMermaid" | "saveDocument">;
  activeDocId?: string;
  activeDocTitle?: string;
  activeDocRevision?: number;
  isBlankActiveDoc?: boolean;
  hasDocWithId?: (id: string) => boolean;
  onSaved: (docId: string) => Promise<void>;
  onNotice: (msg: string) => void;
  onError: (msg: string) => void;
  onClose: () => void;
}

const SAMPLE_MERMAID = `flowchart LR
  subgraph Account [AWS Account]
    subgraph Region [us-east-1]
      subgraph VPC [Production VPC]
        subgraph PubSub [Public Subnet]
          ALB[Application Load Balancer]
        end
        subgraph PrivSub [Private Subnet]
          ECS[Amazon ECS]
        end
      end
      API[Amazon API Gateway]
      LMB[AWS Lambda]
      DDB[Amazon DynamoDB]
      EB[Amazon EventBridge]
      CW[Amazon CloudWatch Logs]
    end
  end
  Users[Users] --> CF[Amazon CloudFront] --> ALB
  ALB --> API -->|invoke| LMB
  LMB --> ECS
  LMB --> DDB
  LMB -.->|events| EB
  LMB -->|logs| CW
`;

export const MermaidImportModal: React.FC<MermaidImportModalProps> = ({
  open,
  api,
  activeDocId,
  activeDocTitle,
  activeDocRevision,
  isBlankActiveDoc = false,
  hasDocWithId,
  onSaved,
  onNotice,
  onError,
  onClose
}) => {
  const [code, setCode] = useState(SAMPLE_MERMAID);
  const [pageName, setPageName] = useState("Mermaid Import");
  const [preview, setPreview] = useState<ImportMermaidResponse | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fileRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) return undefined;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  const handleImportFile = async (file: File | undefined) => {
    if (!file) return;
    try {
      const text = await file.text();
      setCode(text);
      setPreview(null);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to read Mermaid file.");
    }
  };

  const handlePreview = useCallback(async () => {
    if (!code.trim()) {
      setError("Paste Mermaid source code first.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const res = await api.importMermaid(code, {
        documentId: activeDocId || undefined,
        pageName: pageName.trim() || "Mermaid Import"
      });
      setPreview(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Mermaid import preview failed.");
    } finally {
      setBusy(false);
    }
  }, [activeDocId, api, code, pageName]);

  const handleCommit = async () => {
    if (!preview) return;
    setBusy(true);
    setError(null);
    try {
      const doc = preview.document;
      const existingRev =
        activeDocId && activeDocId === doc.meta.id && typeof activeDocRevision === "number"
          ? activeDocRevision
          : hasDocWithId?.(doc.meta.id)
            ? null
            : null;
      const targetId =
        isBlankActiveDoc && activeDocId && activeDocId === doc.meta.id
          ? activeDocId
          : doc.meta.id;
      const expectedRev =
        isBlankActiveDoc && activeDocId === targetId && typeof activeDocRevision === "number"
          ? activeDocRevision
          : existingRev;
      const payload = {
        ...doc,
        meta: {
          ...doc.meta,
          title:
            activeDocTitle && isBlankActiveDoc && activeDocId === doc.meta.id
              ? activeDocTitle
              : doc.meta.title || pageName.trim() || "Mermaid Import"
        }
      };
      const saved = await api.saveDocument(payload, expectedRev, "Imported from Mermaid");
      onNotice(
        `Imported Mermaid into "${saved.document.title}" (${preview.summary.nodes_mapped} nodes, ${preview.summary.edges_mapped} edges).`
      );
      await onSaved(saved.document.id);
      onClose();
    } catch (err) {
      const msg = err instanceof Error ? err.message : "Failed to save Mermaid import.";
      setError(msg);
      onError(msg);
    } finally {
      setBusy(false);
    }
  };

  if (!open) return null;

  const warnings = preview?.warnings ?? [];
  const validationErrors = (preview?.validation.issues ?? []).filter((i) => i.severity === "error");

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Import Mermaid"
      data-testid="mermaid-import-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm"
      onClick={onClose}
    >
      <div
        className="p2a-panel p2a-sh flex max-h-[88vh] w-full max-w-3xl flex-col overflow-hidden rounded-2xl border"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="p2a-bdr flex items-center justify-between border-b px-4 py-3">
          <div>
            <h2 className="p2a-txt text-sm font-bold">Import Mermaid (.mmd / paste)</h2>
            <p className="p2a-muted text-[11px]">
              Parses flowchart/graph &amp; sequenceDiagram into validated AWS Canonical topology.
            </p>
          </div>
          <button
            type="button"
            data-testid="mermaid-close-btn"
            aria-label="Close Mermaid Import"
            onClick={onClose}
            className="p2a-close rounded-lg border p-1.5"
          >
            <IcoX className="h-4 w-4" />
          </button>
        </div>

        <div className="p2a-bdr p2a-bg-s flex flex-wrap items-center gap-2 border-b px-4 py-2">
          <input
            type="file"
            ref={fileRef}
            accept=".mmd,.mermaid,.txt"
            className="hidden"
            data-testid="mermaid-file-input"
            onChange={(e) => void handleImportFile(e.target.files?.[0])}
          />
          <button
            type="button"
            onClick={() => fileRef.current?.click()}
            className="p2a-btn-card rounded-lg border px-2.5 py-1 text-[12px]"
          >
            Upload .mmd
          </button>
          <button
            type="button"
            data-testid="mermaid-load-sample"
            onClick={() => { setCode(SAMPLE_MERMAID); setPreview(null); setError(null); }}
            className="p2a-btn-card rounded-lg border px-2.5 py-1 text-[12px]"
          >
            Load AWS Sample
          </button>
          <input
            type="text"
            value={pageName}
            onChange={(e) => setPageName(e.target.value)}
            placeholder="Page name"
            aria-label="Page name"
            className="p2a-input rounded-lg border px-2.5 py-1 text-[12px]"
          />
          <button
            type="button"
            data-testid="mermaid-preview-btn"
            disabled={busy}
            onClick={() => void handlePreview()}
            className="p2a-bg-aws ml-auto inline-flex items-center gap-1.5 rounded-lg px-3 py-1 text-[12px] font-semibold hover:opacity-90 disabled:opacity-50"
          >
            {busy ? <IcoRefresh className="h-3.5 w-3.5 animate-spin" /> : <IcoCode className="h-3.5 w-3.5" />}
            <span>Preview Diagram</span>
          </button>
        </div>

        {error ? (
          <div role="alert" className="p2a-badge-danger flex items-center gap-2 border-b px-4 py-2 text-[12px]">
            <IcoAlert className="h-3.5 w-3.5 shrink-0" />
            <span>{error}</span>
          </div>
        ) : null}

        <div className="p2a-bg-s grid min-h-[280px] flex-1 gap-3 overflow-y-auto p-4 md:grid-cols-2">
          <textarea
            value={code}
            onChange={(e) => { setCode(e.target.value); setPreview(null); }}
            spellCheck={false}
            aria-label="Mermaid source code"
            data-testid="mermaid-code-input"
            className="p2a-input h-64 w-full rounded-lg border p-3 font-mono text-[12px] leading-relaxed focus:border-amber-500 focus:outline-none md:h-full"
          />
          <div className="p2a-bdr p2a-bg-ch flex flex-col gap-2 rounded-lg border p-3">
            {preview ? (
              <>
                <div className="grid grid-cols-3 gap-2 text-center">
                  <div className="p2a-bdr p2a-bg-s rounded-lg border p-2">
                    <div className="p2a-aws text-base font-bold">{preview.summary.nodes_mapped}</div>
                    <div className="p2a-muted text-[11px]">Nodes</div>
                  </div>
                  <div className="p2a-bdr p2a-bg-s rounded-lg border p-2">
                    <div className="p2a-tinf text-base font-bold">{preview.summary.containers_mapped}</div>
                    <div className="p2a-muted text-[11px]">Containers</div>
                  </div>
                  <div className="p2a-bdr p2a-bg-s rounded-lg border p-2">
                    <div className="p2a-tok text-base font-bold">{preview.summary.edges_mapped}</div>
                    <div className="p2a-muted text-[11px]">Edges</div>
                  </div>
                </div>
                <div className="p2a-sub text-[11px]">
                  Fidelity: <span className="p2a-txt font-mono">{preview.fidelity}</span> · Validator errors:{" "}
                  <span className={`font-mono font-semibold ${validationErrors.length > 0 ? "p2a-terr" : "p2a-tok"}`}>
                    {validationErrors.length}
                  </span>
                </div>
                {validationErrors.length > 0 ? (
                  <div className="p2a-badge-danger max-h-32 overflow-y-auto rounded border p-2 text-[11px]">
                    <div className="mb-1 font-semibold">{validationErrors.length} validator error(s)</div>
                    <ul className="list-disc space-y-0.5 pl-4">
                      {validationErrors.slice(0, 6).map((issue, idx) => (
                        <li key={idx}>
                          {issue.code ? `${issue.code}: ` : ""}
                          {issue.message}
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : null}
                {warnings.length > 0 ? (
                  <div className="p2a-btn-accent max-h-40 overflow-y-auto rounded border p-2 text-[11px]">
                    <div className="mb-1 font-semibold">{warnings.length} warning(s)</div>
                    <ul className="list-disc space-y-0.5 pl-4">
                      {warnings.slice(0, 8).map((w, idx) => (
                        <li key={idx}>{typeof w === "string" ? w : w.message}</li>
                      ))}
                    </ul>
                  </div>
                ) : validationErrors.length === 0 ? (
                  <div className="p2a-tok text-[11px]">All nodes matched AWS services with zero warnings and zero validation errors.</div>
                ) : null}
              </>
            ) : (
              <div className="p2a-muted flex flex-1 items-center justify-center text-center text-[12px]">
                Click <strong className="p2a-aws mx-1">Preview Diagram</strong> to parse Mermaid with Rust catalog matching.
              </div>
            )}
          </div>
        </div>

        <div className="p2a-bdr p2a-bg-s flex items-center justify-end gap-2 border-t px-4 py-2.5">
          <button type="button" onClick={onClose} className="p2a-btn-card rounded-lg border px-3 py-1 text-[12px]">
            Cancel
          </button>
          <button
            type="button"
            data-testid="mermaid-commit-btn"
            disabled={!preview || busy}
            onClick={() => void handleCommit()}
            className="rounded-lg bg-emerald-600 px-3.5 py-1 text-[12px] font-semibold text-white hover:bg-emerald-500 disabled:opacity-40"
          >
            Import to Canvas
          </button>
        </div>
      </div>
    </div>
  );
};

/**
 * Workspace document actions: sample creation, save copy, rename, file import,
 * artifact export, catalog sync, and discovery approval.
 */

import { useCallback, type Dispatch, type MutableRefObject, type SetStateAction } from "react";

import { triggerArtifactDownload, type LocalCanvasApiPort } from "../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  DocumentSummary,
  ExportFormat,
  LayoutResult,
  ResolvedTheme,
  SampleId,
  VersionSummary,
  WorkbenchTab
} from "../api/types";
import type { CommitDocOptions, LatestDocSnapshot } from "./useWorkspaceDocs";

const EXAMPLE_DOC_PREFIXES = [
  "golden_aws_workload_discovery",
  "golden_logical_architecture",
  "golden_logical_order_platform",
  "golden_shorthand",
  "shorthand_serverless_api",
  "sample_ha_three_tier",
  "sample_event_driven_eda"
];

export function isExampleDocumentId(id: string): boolean {
  return EXAMPLE_DOC_PREFIXES.some((p) => id.startsWith(p));
}

export function isExampleDocument(doc: ArchitectureDocument | null): boolean {
  if (!doc) return false;
  const tags = doc.meta.tags ?? [];
  if (tags.includes("user-project")) return false;
  if (tags.some((t) => t === "p2a-example" || t.startsWith("sample:"))) return true;
  return isExampleDocumentId(doc.meta.id);
}

export function readDocIdFromHash(): string {
  if (typeof window === "undefined") return "";
  const match = window.location.hash.match(/(?:^#|&)doc=([^&]+)/);
  if (!match) return "";
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return "";
  }
}

export function readPageIdFromHash(): string {
  if (typeof window === "undefined") return "";
  const match = window.location.hash.match(/(?:^#|&)page=([^&]+)/);
  if (!match) return "";
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return "";
  }
}

export function writeDocIdToHash(docId: string, pageId?: string): void {
  if (typeof window === "undefined") return;
  const target = docId
    ? pageId
      ? `#doc=${encodeURIComponent(docId)}&page=${encodeURIComponent(pageId)}`
      : `#doc=${encodeURIComponent(docId)}`
    : "";
  if (window.location.hash !== target) {
    try {
      window.history.replaceState(
        null,
        "",
        `${window.location.pathname}${window.location.search}${target}`
      );
    } catch {
      // Ignore history errors in restricted sandboxes.
    }
  }
}

export function buildIconAssetIndex(entries: CatalogIconEntry[]): Record<string, string> {
  const map: Record<string, string> = {};
  for (const item of entries) {
    if (!item.asset) continue;
    map[item.slug.toLowerCase()] = item.asset;
    map[item.id.toLowerCase()] = item.asset;
    if (item.name) map[item.name.toLowerCase()] = item.asset;
    if (item.aka) map[item.aka.toLowerCase()] = item.asset;
  }
  return map;
}

export interface UseDocumentActionsOptions {
  api: LocalCanvasApiPort;
  resolvedTheme: ResolvedTheme;
  activeDocId: string;
  documents: DocumentSummary[];
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  syncLatestDocState: (
    docId: string,
    doc: ArchitectureDocument | null,
    rev: number,
    topoFp: string,
    fullFp: string,
    nextLayout: LayoutResult | null
  ) => void;
  commitDocState: (
    docId: string,
    doc: ArchitectureDocument,
    rev: number,
    topoFp: string,
    fullFp: string,
    nextLayout: LayoutResult | null,
    opts?: CommitDocOptions
  ) => void;
  setDocuments: Dispatch<SetStateAction<DocumentSummary[]>>;
  setVersions: Dispatch<SetStateAction<VersionSummary[]>>;
  setRedoStack: Dispatch<SetStateAction<string[]>>;
  setActiveDoc: Dispatch<SetStateAction<ArchitectureDocument | null>>;
  setRevision: Dispatch<SetStateAction<number>>;
  setTopoFp: Dispatch<SetStateAction<string>>;
  setCatalogMode: Dispatch<SetStateAction<string>>;
  setCatalogRevision: Dispatch<SetStateAction<number>>;
  refreshDocLists: (docId: string) => Promise<void>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
}

export function useDocumentActions(opts: UseDocumentActionsOptions) {
  const {
    api,
    resolvedTheme,
    activeDocId,
    documents,
    latestDocRef,
    enqueueWrite,
    syncLatestDocState,
    commitDocState,
    setDocuments,
    setVersions,
    setRedoStack,
    setActiveDoc,
    setRevision,
    setTopoFp,
    setCatalogMode,
    setCatalogRevision,
    refreshDocLists,
    refreshAll,
    onSwitchTab,
    setBusy,
    showInfo,
    showError
  } = opts;

  const handleSyncCatalog = useCallback(async () => {
    try {
      const res = await api.syncCatalog();
      setCatalogMode(res.sync.asset_mode);
      setCatalogRevision((r) => r + 1);
      await refreshAll();
      showInfo(
        `Synced official AWS Architecture Icons (${res.sync.total_icons} icons, release ${res.sync.release_date ?? "latest"}).`
      );
    } catch (err) {
      showError(err);
    }
  }, [api, setCatalogMode, setCatalogRevision, refreshAll, showError, showInfo]);

  const handleCreateSample = useCallback(
    async (sampleId: SampleId, customTitle?: string) => {
      setBusy(true);
      try {
        let resolvedTitle = customTitle?.trim() || undefined;
        if (sampleId === "blank" && !resolvedTitle) {
          const existingTitles = new Set(documents.map((d) => d.title.trim().toLowerCase()));
          if (!existingTitles.has("my aws architecture")) {
            resolvedTitle = "My AWS Architecture";
          } else {
            let idx = 2;
            while (existingTitles.has(`my aws architecture ${idx}`)) idx += 1;
            resolvedTitle = `My AWS Architecture ${idx}`;
          }
        }
        const res = resolvedTitle
          ? await api.createFromSample(sampleId, { title: resolvedTitle })
          : await api.createFromSample(sampleId);
        commitDocState(
          res.summary.id,
          res.document,
          res.summary.document_revision,
          res.topology_fingerprint,
          res.full_fingerprint,
          res.layouts[0] ?? null,
          { selectDoc: true, clearSelection: true, fit: true }
        );
        onSwitchTab("canvas");
        await refreshDocLists(res.summary.id);
        showInfo(
          sampleId === "blank"
            ? `Created blank project "${res.summary.title}" — all edits are saved across reload.`
            : `Loaded AWS example "${res.summary.title}" (auto-resets on reload; click Save Copy to keep edits).`
        );
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, documents, commitDocState, onSwitchTab, refreshDocLists, setBusy, showInfo, showError]
  );

  const handleSaveCopy = useCallback(async () => {
    if (!activeDocId) return;
    setBusy(true);
    try {
      const res = await api.saveCopy(activeDocId);
      commitDocState(
        res.summary.id,
        res.document,
        res.summary.document_revision,
        res.topology_fingerprint,
        res.full_fingerprint,
        res.layouts[0] ?? null,
        { selectDoc: true, clearSelection: true, fit: true }
      );
      onSwitchTab("canvas");
      await refreshDocLists(res.summary.id);
      showInfo(`Saved persistent copy "${res.summary.title}" — all edits survive reload.`);
    } catch (err) {
      showError(err);
    } finally {
      setBusy(false);
    }
  }, [api, activeDocId, commitDocState, onSwitchTab, refreshDocLists, setBusy, showInfo, showError]);

  const handleRenameDocument = useCallback(
    (docId: string, nextTitle: string) => {
      const trimmed = nextTitle.trim();
      if (!docId || !trimmed) return;
      return enqueueWrite(async () => {
        setBusy(true);
        try {
          const cur = latestDocRef.current;
          const isCurrent = cur.docId === docId && cur.doc !== null;
          const sourceDoc = isCurrent && cur.doc ? cur.doc : await api.getDocument(docId);
          if (sourceDoc.meta.title.trim() === trimmed) return;
          const expectedRev = isCurrent ? cur.revision : sourceDoc.document_revision;
          const updatedDoc: ArchitectureDocument = {
            ...sourceDoc,
            document_revision: expectedRev + 1,
            meta: { ...sourceDoc.meta, title: trimmed }
          };
          const saved = await api.saveDocument(
            updatedDoc,
            expectedRev,
            `Renamed canvas to "${trimmed}"`
          );
          setDocuments((prev) =>
            prev.map((d) => (d.id === saved.document.id ? saved.document : d))
          );
          if (isCurrent) {
            const committedDoc = { ...updatedDoc, document_revision: saved.document.document_revision };
            syncLatestDocState(
              docId,
              committedDoc,
              saved.document.document_revision,
              saved.document.topology_fingerprint,
              saved.document.full_fingerprint,
              null
            );
            setRedoStack([]);
            setActiveDoc(committedDoc);
            setRevision(saved.document.document_revision);
            setTopoFp(saved.document.topology_fingerprint);
            setVersions(await api.listVersions(docId));
          }
          showInfo(`Renamed canvas to "${saved.document.title}".`);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      });
    },
    [
      api,
      enqueueWrite,
      latestDocRef,
      syncLatestDocState,
      setDocuments,
      setRedoStack,
      setActiveDoc,
      setRevision,
      setTopoFp,
      setVersions,
      setBusy,
      showInfo,
      showError
    ]
  );

  const handleFileImport = useCallback(
    async (file: File) => {
      setBusy(true);
      try {
        const text = await file.text();
        const lower = file.name.toLowerCase();
        if (lower.endsWith(".drawio") || lower.endsWith(".xml")) {
          const preview = await api.importDrawio(text, {
            documentId: file.name.replace(/\.[^.]+$/, "").replace(/[^a-zA-Z0-9_-]/g, "_")
          });
          const saved = await api.saveDocument(
            preview.document,
            null,
            `Imported ${file.name} (${preview.fidelity})`
          );
          await refreshAll(saved.document.id);
          showInfo(
            `Imported Draw.io "${file.name}" (${preview.fidelity}, ${preview.warnings.length} warning(s)).`
          );
        } else {
          const fmt = lower.endsWith(".json") ? "json" : "yaml";
          const res = await api.importYaml(text, { format: fmt, save: true });
          await refreshAll(res.summary?.id ?? res.document.meta.id);
          showInfo(`Imported "${file.name}" and validated with Rust schema + AWS rules.`);
        }
        onSwitchTab("canvas");
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, refreshAll, onSwitchTab, setBusy, showInfo, showError]
  );

  const handleExport = useCallback(
    async (format: ExportFormat, scale = 1.0) => {
      if (!activeDocId) return;
      setBusy(true);
      try {
        const pageId = latestDocRef.current.pageId;
        const artifact = await api.exportArtifact(activeDocId, format, {
          theme: resolvedTheme,
          scale,
          ...(pageId ? { pageId } : {})
        });
        triggerArtifactDownload(activeDocId, artifact);
        showInfo(`Exported ${format.toUpperCase()} (${artifact.fidelity}) — downloaded file.`);
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, activeDocId, latestDocRef, resolvedTheme, setBusy, showInfo, showError]
  );

  const handleAddPage = useCallback(
    (name: string, direction?: string) =>
      enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId || !name.trim()) return;
        setBusy(true);
        try {
          const res = await api.addPage(cur.docId, cur.revision, name.trim(), direction);
          const nextLayout = res.layouts.find((l) => l.page_id === res.page_id) ?? res.layouts[0] ?? null;
          commitDocState(
            cur.docId,
            res.document,
            res.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            nextLayout,
            { pageId: res.page_id, clearSelection: true, fit: true }
          );
          await refreshDocLists(cur.docId);
          showInfo(`Added page "${name.trim()}".`);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, refreshDocLists, setBusy, showInfo, showError]
  );

  const handleRenamePage = useCallback(
    (pageId: string, name: string) =>
      enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId || !name.trim()) return;
        setBusy(true);
        try {
          const res = await api.renamePage(cur.docId, pageId, cur.revision, name.trim());
          const keepId = cur.pageId || pageId;
          const nextLayout = res.layouts.find((l) => l.page_id === keepId) ?? res.layouts[0] ?? null;
          commitDocState(
            cur.docId,
            res.document,
            res.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            nextLayout,
            { pageId: keepId }
          );
          await refreshDocLists(cur.docId);
          showInfo(`Renamed page to "${name.trim()}".`);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, refreshDocLists, setBusy, showInfo, showError]
  );

  const handleDeletePage = useCallback(
    (pageId: string, approved: boolean) =>
      enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId) return;
        setBusy(true);
        try {
          const res = await api.deletePage(cur.docId, pageId, cur.revision, approved);
          const nextPageId =
            cur.pageId === pageId
              ? res.document.pages[0]?.id ?? "page_main"
              : cur.pageId || res.document.pages[0]?.id || "page_main";
          const nextLayout = res.layouts.find((l) => l.page_id === nextPageId) ?? res.layouts[0] ?? null;
          commitDocState(
            cur.docId,
            res.document,
            res.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            nextLayout,
            { pageId: nextPageId, clearSelection: cur.pageId === pageId, fit: cur.pageId === pageId }
          );
          await refreshDocLists(cur.docId);
          showInfo("Deleted page.");
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, refreshDocLists, setBusy, showInfo, showError]
  );

  const handleApproveDiscoveredDoc = useCallback(
    async (doc: ArchitectureDocument) => {
      setBusy(true);
      try {
        const existing = documents.find((d) => d.id === doc.meta.id);
        const saved = await api.saveDocument(
          doc,
          existing ? existing.document_revision : null,
          "Approved AWS discovery preview"
        );
        await refreshAll(saved.document.id);
        onSwitchTab("canvas");
        showInfo(
          `Saved discovered architecture "${saved.document.title}" (rev ${saved.document.document_revision}).`
        );
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, documents, refreshAll, onSwitchTab, setBusy, showInfo, showError]
  );

  return {
    handleSyncCatalog,
    handleCreateSample,
    handleSaveCopy,
    handleRenameDocument,
    handleFileImport,
    handleExport,
    handleApproveDiscoveredDoc,
    handleAddPage,
    handleRenamePage,
    handleDeletePage
  };
}

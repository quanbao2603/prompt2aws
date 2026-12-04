import React, { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, RefreshCw, WifiOff, X } from "lucide-react";

import { LocalCanvasApiClient, triggerArtifactDownload } from "./api/client";
import type {
  AiImageAttachment,
  AiProgressEvent,
  AiProposalDto,
  ArchitectureDocument,
  ByokProvider,
  ByokStatusMap,
  CatalogIconEntry,
  DocumentSummary,
  ExportFormat,
  LayoutResult,
  NetworkState,
  SampleId,
  ThemePreset,
  VersionSummary,
  WorkbenchTab
} from "./api/types";
import {
  buildAddCatalogNodeTopologyPatch,
  buildAddContainerTopologyPatch,
  buildAdoptContainedNodesTopologyPatch,
  buildBatchDeleteElementsTopologyPatch,
  buildBatchPinLayoutPatch,
  buildConnectNodesTopologyPatch,
  buildDeleteElementTopologyPatch,
  buildQuickConnectTopologyPatch,
  buildUpdateContainerTopologyPatch,
  buildUpdateNodeTopologyPatch,
  computeDirectionalPosition,
  mapGroupSlugToContainerKind,
  planVisualHierarchySync,
  resolveValidParentForContainer,
  type DeleteElementTarget,
  type PinElementTarget,
  type PreviewDiffSets,
  type QuickConnectDirection
} from "./canvas/layoutAdapter";
import type { AiMode } from "./components/AiAssistantDrawer";
import { ArchitectureCanvas, type SelectedElement } from "./components/ArchitectureCanvas";
import { CanvasToolDock, type LeftDockPanel } from "./components/CanvasToolDock";
import { TopToolbar } from "./components/TopToolbar";

const CatalogSidebar = lazy(() =>
  import("./components/CatalogSidebar").then((m) => ({ default: m.CatalogSidebar }))
);

const AiAssistantDrawer = lazy(() =>
  import("./components/AiAssistantDrawer").then((m) => ({ default: m.AiAssistantDrawer }))
);

const PropertiesPanel = lazy(() =>
  import("./components/PropertiesPanel").then((m) => ({ default: m.PropertiesPanel }))
);

const VersionHistoryModal = lazy(() =>
  import("./components/VersionHistoryModal").then((m) => ({ default: m.VersionHistoryModal }))
);
const TerraformWorkbenchView = lazy(() =>
  import("./components/WorkbenchViews").then((m) => ({ default: m.TerraformWorkbenchView }))
);
const PricingWorkbenchView = lazy(() =>
  import("./components/WorkbenchViews").then((m) => ({ default: m.PricingWorkbenchView }))
);
const SimulationWorkbenchView = lazy(() =>
  import("./components/WorkbenchViews").then((m) => ({ default: m.SimulationWorkbenchView }))
);
const DiscoveryWorkbenchView = lazy(() =>
  import("./components/WorkbenchViews").then((m) => ({ default: m.DiscoveryWorkbenchView }))
);
const FindingsWorkbenchView = lazy(() =>
  import("./components/GovernanceViews").then((m) => ({ default: m.FindingsWorkbenchView }))
);
const DriftWorkbenchView = lazy(() =>
  import("./components/GovernanceViews").then((m) => ({ default: m.DriftWorkbenchView }))
);

interface AppProps {
  client?: LocalCanvasApiClient;
}

function isExampleDocumentId(id: string): boolean {
  return (
    id.startsWith("golden_aws_workload_discovery") ||
    id.startsWith("golden_logical_architecture") ||
    id.startsWith("golden_logical_order_platform") ||
    id.startsWith("golden_shorthand") ||
    id.startsWith("shorthand_serverless_api") ||
    id.startsWith("sample_ha_three_tier") ||
    id.startsWith("sample_event_driven_eda")
  );
}

function isExampleDocument(doc: ArchitectureDocument | null): boolean {
  if (!doc) return false;
  const tags = doc.meta.tags ?? [];
  if (tags.includes("user-project")) return false;
  if (tags.some((t) => t === "p2a-example" || t.startsWith("sample:"))) {
    return true;
  }
  return isExampleDocumentId(doc.meta.id);
}

function readDocIdFromHash(): string {
  if (typeof window === "undefined") return "";
  const match = window.location.hash.match(/(?:^#|&)doc=([^&]+)/);
  if (!match) return "";
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return "";
  }
}

function writeDocIdToHash(docId: string): void {
  if (typeof window === "undefined") return;
  const target = docId ? `#doc=${encodeURIComponent(docId)}` : "";
  if (window.location.hash !== target) {
    try {
      window.history.replaceState(null, "", `${window.location.pathname}${window.location.search}${target}`);
    } catch {
      // Ignore history errors in restricted test sandboxes.
    }
  }
}

export const App: React.FC<AppProps> = ({ client }) => {
  const api = useMemo(() => client ?? new LocalCanvasApiClient(), [client]);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const [networkState, setNetworkState] = useState<NetworkState>("local-only");
  const [catalogMode, setCatalogMode] = useState("metadata-only");
  const [documents, setDocuments] = useState<DocumentSummary[]>([]);
  const [activeDocId, setActiveDocId] = useState<string>("");
  const [activeDoc, setActiveDoc] = useState<ArchitectureDocument | null>(null);
  const [layout, setLayout] = useState<LayoutResult | null>(null);
  const [revision, setRevision] = useState<number>(0);
  const [topoFp, setTopoFp] = useState<string>("");
  const [versions, setVersions] = useState<VersionSummary[]>([]);
  const [redoStack, setRedoStack] = useState<string[]>([]);

  const [theme, setTheme] = useState<ThemePreset>("system");
  const [activeTab, setActiveTab] = useState<WorkbenchTab>("canvas");
  const [selected, setSelected] = useState<SelectedElement | null>(null);
  const [bottleneckNodeIds, setBottleneckNodeIds] = useState<ReadonlySet<string>>(new Set());
  const [iconAssetBySlug, setIconAssetBySlug] = useState<Record<string, string>>({});
  const [catalogEntries, setCatalogEntries] = useState<CatalogIconEntry[]>([]);
  const [catalogRevision, setCatalogRevision] = useState(0);
  const [fitSignal, setFitSignal] = useState(0);

  const [aiMode, setAiMode] = useState<AiMode>("patch");
  const [leftPanel, setLeftPanel] = useState<LeftDockPanel>(null);
  const [aiDrawerOpen, setAiDrawerOpen] = useState(false);
  const [showMiniMap, setShowMiniMap] = useState(false);
  const [proposal, setProposal] = useState<AiProposalDto | null>(null);
  const [visualPreviewActive, setVisualPreviewActive] = useState(false);
  const [aiProgressEvents, setAiProgressEvents] = useState<AiProgressEvent[]>([]);
  const aiRequestIdRef = useRef<string | null>(null);
  const [byokStatus, setByokStatus] = useState<ByokStatusMap>({
    openai: false,
    gemini: false,
    bedrock: false,
    openai_compatible: false,
    ollama: true,
    mock: true
  });
  const [versionsOpen, setVersionsOpen] = useState(false);

  const [busy, setBusy] = useState(false);
  const [browserOffline, setBrowserOffline] = useState(
    typeof navigator !== "undefined" ? !navigator.onLine : false
  );
  const [banner, setBanner] = useState<{ kind: "info" | "error"; text: string } | null>(null);

  const showInfo = useCallback((text: string) => setBanner({ kind: "info", text }), []);
  const showError = useCallback(
    (err: unknown) =>
      setBanner({ kind: "error", text: err instanceof Error ? err.message : String(err) }),
    []
  );

  // Authoritative latest CAS state + serial write queue so rapid edits (e.g. blur Subtitle + drag)
  // never race on stale document_revision / fingerprints.
  const latestDocRef = useRef<{
    docId: string;
    revision: number;
    topoFp: string;
    fullFp: string;
    pageId: string;
    doc: ArchitectureDocument | null;
    layout: LayoutResult | null;
  }>({
    docId: "",
    revision: 0,
    topoFp: "",
    fullFp: "",
    pageId: "page_main",
    doc: null,
    layout: null
  });
  const writeQueueRef = useRef<Promise<void>>(Promise.resolve());
  const viewportCenterRef = useRef<(() => { x: number; y: number }) | null>(null);

  const syncLatestDocState = useCallback(
    (
      docId: string,
      doc: ArchitectureDocument | null,
      rev: number,
      nextTopoFp: string,
      nextFullFp: string,
      nextLayout: LayoutResult | null
    ) => {
      const resolvedLayout = doc === null ? null : nextLayout ?? latestDocRef.current.layout;
      latestDocRef.current = {
        docId,
        revision: rev,
        topoFp: nextTopoFp,
        fullFp: nextFullFp,
        pageId: resolvedLayout?.page_id ?? doc?.pages?.[0]?.id ?? "page_main",
        doc,
        layout: resolvedLayout
      };
    },
    []
  );

  const enqueueWrite = useCallback((task: () => Promise<void>) => {
    writeQueueRef.current = writeQueueRef.current.then(task, task);
    return writeQueueRef.current;
  }, []);

  const clearProposal = useCallback(() => {
    setProposal(null);
    setVisualPreviewActive(false);
    setAiProgressEvents([]);
    aiRequestIdRef.current = null;
  }, []);

  const loadDocument = useCallback(
    async (docId: string, opts?: { autoResetExample?: boolean }) => {
      clearProposal();
      if (!docId) {
        syncLatestDocState("", null, 0, "", "", null);
        setActiveDoc(null);
        setLayout(null);
        setVersions([]);
        writeDocIdToHash("");
        return;
      }
      const layoutRes = await api.getLayout(docId);
      if (opts?.autoResetExample && isExampleDocument(layoutRes.document)) {
        const resetRes = await api.resetSample(docId);
        const [docs, vers] = await Promise.all([
          api.listDocuments(),
          api.listVersions(docId)
        ]);
        const nextTopo = resetRes.topology_fingerprint || resetRes.layouts[0]?.topology_fingerprint || "";
        const nextFull = resetRes.full_fingerprint || resetRes.layouts[0]?.full_fingerprint || "";
        const nextLayout = resetRes.layouts[0] ?? null;
        syncLatestDocState(docId, resetRes.document, resetRes.summary.document_revision, nextTopo, nextFull, nextLayout);
        setDocuments(docs);
        setActiveDocId(docId);
        writeDocIdToHash(docId);
        setActiveDoc(resetRes.document);
        setRevision(resetRes.summary.document_revision);
        setTopoFp(nextTopo);
        setLayout(nextLayout);
        setVersions(vers);
        setSelected(null);
        setRedoStack([]);
        setFitSignal((s) => s + 1);
        showInfo(`Reset AWS example "${resetRes.summary.title}" to its original layout.`);
        return;
      }
      const vers = await api.listVersions(docId);
      const nextTopo = layoutRes.topology_fingerprint || layoutRes.layouts[0]?.topology_fingerprint || "";
      const nextFull = layoutRes.full_fingerprint || layoutRes.layouts[0]?.full_fingerprint || "";
      const nextLayout = layoutRes.layouts[0] ?? null;
      syncLatestDocState(docId, layoutRes.document, layoutRes.document_revision, nextTopo, nextFull, nextLayout);
      setActiveDocId(docId);
      writeDocIdToHash(docId);
      setActiveDoc(layoutRes.document);
      setRevision(layoutRes.document_revision);
      setTopoFp(nextTopo);
      setLayout(nextLayout);
      setVersions(vers);
      setSelected(null);
      setFitSignal((s) => s + 1);
    },
    [api, clearProposal, showInfo, syncLatestDocState]
  );

  const refreshAll = useCallback(
    async (preferredDocId?: string, opts?: { autoResetExample?: boolean }) => {
      try {
        const [health, docs, byok, catalog] = await Promise.all([
          api.getHealth(),
          api.listDocuments(),
          api.getByokStatus().catch(() => ({
            openai: false,
            gemini: false,
            ollama: true,
            mock: true
          })),
          api.searchCatalog("", 1000).catch(() => null)
        ]);
        setNetworkState(health.network_state);
        setCatalogMode(health.catalog_asset_mode ?? "metadata-only");
        setDocuments(docs);
        setByokStatus(byok);

        if (catalog) {
          setCatalogEntries(catalog.results);
          if (catalog.asset_mode === "with-assets") {
            const map: Record<string, string> = {};
            for (const item of catalog.results) {
              if (item.asset) {
                map[item.slug.toLowerCase()] = item.asset;
                map[item.id.toLowerCase()] = item.asset;
                if (item.aka) {
                  map[item.aka.toLowerCase()] = item.asset;
                }
              }
            }
            setIconAssetBySlug(map);
          }
        }

        const hashDocId = readDocIdFromHash();
        const userDocs = docs.filter((d) => !isExampleDocumentId(d.id));
        const targetId =
          preferredDocId ??
          (activeDocId && docs.some((d) => d.id === activeDocId)
            ? activeDocId
            : hashDocId && docs.some((d) => d.id === hashDocId)
              ? hashDocId
              : userDocs[0]?.id ?? "");
        if (targetId) {
          await loadDocument(targetId, { autoResetExample: opts?.autoResetExample });
        } else {
          setActiveDocId("");
          writeDocIdToHash("");
          setActiveDoc(null);
          setLayout(null);
          setVersions([]);
        }
      } catch (err) {
        showError(err);
      }
    },
    [api, activeDocId, loadDocument, showError]
  );

  // Initial bootstrap + SSE live subscription + offline detection.
  useEffect(() => {
    void refreshAll(undefined, { autoResetExample: true });
    const unsub = api.subscribeEvents((env) => {
      if (env.event === "ai_progress") {
        const ev = env.data as unknown as AiProgressEvent;
        const activeReq = aiRequestIdRef.current;
        if (!activeReq || !ev.request_id || ev.request_id === activeReq) {
          setAiProgressEvents((prev) => [...prev.slice(-19), ev]);
        }
        return;
      }
      if (env.event !== "connected") {
        void api.listDocuments().then(setDocuments).catch(() => undefined);
      }
    });
    const onOffline = () => setBrowserOffline(true);
    const onOnline = () => {
      setBrowserOffline(false);
      void refreshAll();
    };
    window.addEventListener("offline", onOffline);
    window.addEventListener("online", onOnline);
    return () => {
      unsub();
      window.removeEventListener("offline", onOffline);
      window.removeEventListener("online", onOnline);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [api]);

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
  }, [api, refreshAll, showError, showInfo]);

  const handleCreateSample = useCallback(
    async (sampleId: SampleId, customTitle?: string) => {
      setBusy(true);
      try {
        let resolvedTitle = customTitle?.trim() || undefined;
        if (sampleId === "blank" && !resolvedTitle) {
          const existingTitles = new Set(
            documents.map((d) => d.title.trim().toLowerCase())
          );
          if (!existingTitles.has("my aws architecture")) {
            resolvedTitle = "My AWS Architecture";
          } else {
            let idx = 2;
            while (existingTitles.has(`my aws architecture ${idx}`)) {
              idx += 1;
            }
            resolvedTitle = `My AWS Architecture ${idx}`;
          }
        }
        const res = resolvedTitle
          ? await api.createFromSample(sampleId, { title: resolvedTitle })
          : await api.createFromSample(sampleId);
        const nextLayout = res.layouts[0] ?? null;
        syncLatestDocState(
          res.summary.id,
          res.document,
          res.summary.document_revision,
          res.topology_fingerprint,
          res.full_fingerprint,
          nextLayout
        );
        setRedoStack([]);
        setActiveDocId(res.summary.id);
        writeDocIdToHash(res.summary.id);
        setActiveDoc(res.document);
        setRevision(res.summary.document_revision);
        setTopoFp(res.topology_fingerprint);
        setLayout(nextLayout);
        setActiveTab("canvas");
        setSelected(null);
        setFitSignal((s) => s + 1);
        const [docs, vers] = await Promise.all([
          api.listDocuments(),
          api.listVersions(res.summary.id)
        ]);
        setDocuments(docs);
        setVersions(vers);
        if (sampleId === "blank") {
          showInfo(`Created blank project "${res.summary.title}" — all edits are saved across reload.`);
        } else {
          showInfo(
            `Loaded AWS example "${res.summary.title}" (auto-resets on reload; click Save Copy to keep edits).`
          );
        }
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, documents, syncLatestDocState, showInfo, showError]
  );

  const handleSaveCopy = useCallback(async () => {
    if (!activeDocId) return;
    setBusy(true);
    try {
      const res = await api.saveCopy(activeDocId);
      const nextLayout = res.layouts[0] ?? null;
      syncLatestDocState(
        res.summary.id,
        res.document,
        res.summary.document_revision,
        res.topology_fingerprint,
        res.full_fingerprint,
        nextLayout
      );
      setRedoStack([]);
      setActiveDocId(res.summary.id);
      writeDocIdToHash(res.summary.id);
      setActiveDoc(res.document);
      setRevision(res.summary.document_revision);
      setTopoFp(res.topology_fingerprint);
      setLayout(nextLayout);
      setActiveTab("canvas");
      setSelected(null);
      setFitSignal((s) => s + 1);
      const [docs, vers] = await Promise.all([
        api.listDocuments(),
        api.listVersions(res.summary.id)
      ]);
      setDocuments(docs);
      setVersions(vers);
      showInfo(`Saved persistent copy "${res.summary.title}" — all edits survive reload.`);
    } catch (err) {
      showError(err);
    } finally {
      setBusy(false);
    }
  }, [api, activeDocId, syncLatestDocState, showInfo, showError]);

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
          if (sourceDoc.meta.title.trim() === trimmed) {
            return;
          }
          const expectedRev = isCurrent ? cur.revision : sourceDoc.document_revision;
          const updatedDoc: ArchitectureDocument = {
            ...sourceDoc,
            document_revision: expectedRev + 1,
            meta: {
              ...sourceDoc.meta,
              title: trimmed
            }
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
            const committedDoc: ArchitectureDocument = {
              ...updatedDoc,
              document_revision: saved.document.document_revision
            };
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
            const vers = await api.listVersions(docId);
            setVersions(vers);
          }
          showInfo(`Renamed canvas to "${saved.document.title}".`);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      });
    },
    [api, enqueueWrite, syncLatestDocState, showInfo, showError]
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
          const importedId = res.summary?.id ?? res.document.meta.id;
          await refreshAll(importedId);
          showInfo(`Imported "${file.name}" and validated with Rust schema + AWS rules.`);
        }
        setActiveTab("canvas");
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, refreshAll, showInfo, showError]
  );

  const handlePinElements = useCallback(
    (items: PinElementTarget[]) => {
      if (items.length === 0) return Promise.resolve();
      return enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId) return;
        setBusy(true);
        try {
          const reqId = `drag-${Date.now()}`;
          const payload = buildBatchPinLayoutPatch(
            cur.pageId,
            cur.revision,
            cur.fullFp,
            items,
            reqId
          );
          const res = await api.applyLayoutPatch(cur.docId, payload);
          const nextLayout = res.layouts[0] ?? null;
          syncLatestDocState(
            cur.docId,
            res.document,
            res.summary.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            nextLayout
          );
          setRedoStack([]);
          setActiveDoc(res.document);
          setRevision(res.summary.document_revision);
          setDocuments((prev) => prev.map((d) => (d.id === res.summary.id ? res.summary : d)));
          setTopoFp(res.topology_fingerprint);
          setLayout(nextLayout);
          const vers = await api.listVersions(cur.docId);
          setVersions(vers);
          if (items.length === 1) {
            const one = items[0];
            showInfo(
              `Saved position for "${one.id}" at (${Math.round(one.x)}, ${Math.round(one.y)}).`
            );
          } else {
            showInfo(`Saved positions for ${items.length} elements.`);
          }
        } catch (err) {
          showError(err);
          // Rollback canvas positions from authoritative server state on CAS conflict.
          void loadDocument(cur.docId);
        } finally {
          setBusy(false);
        }
      });
    },
    [api, enqueueWrite, syncLatestDocState, loadDocument, showInfo, showError]
  );

  const enqueueTopologyMutation = useCallback(
    (
      buildPayload: (cur: {
        docId: string;
        revision: number;
        topoFp: string;
        fullFp: string;
        pageId: string;
        doc: ArchitectureDocument | null;
      }) => {
        payload: Parameters<LocalCanvasApiClient["applyTopologyPatch"]>[1];
        successMsg: string;
        onBeforeApply?: () => void;
      } | null
    ) => {
      return enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId || !cur.doc) return;
        const built = buildPayload(cur);
        if (!built) return;
        built.onBeforeApply?.();
        setBusy(true);
        try {
          const res = await api.applyTopologyPatch(cur.docId, built.payload);
          const nextLayout = res.layouts[0] ?? null;
          syncLatestDocState(
            cur.docId,
            res.document,
            res.summary.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            nextLayout
          );
          setRedoStack([]);
          setActiveDoc(res.document);
          setRevision(res.summary.document_revision);
          setTopoFp(res.topology_fingerprint);
          setLayout(nextLayout);
          const [docs, vers] = await Promise.all([
            api.listDocuments(),
            api.listVersions(cur.docId)
          ]);
          setDocuments(docs);
          setVersions(vers);
          showInfo(built.successMsg);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      });
    },
    [api, enqueueWrite, syncLatestDocState, showInfo, showError]
  );

  const handleAddCatalogService = useCallback(
    (entry: CatalogIconEntry) => {
      const selectedContainerId = selected?.type === "container" ? selected.id : null;
      void enqueueWrite(async () => {
        const cur = latestDocRef.current;
        const page = cur.doc?.pages?.[0];
        if (!cur.docId || !cur.doc || !page) return;

        let payload: Parameters<LocalCanvasApiClient["applyTopologyPatch"]>[1];
        let addedType: "node" | "container";
        let addedId: string;
        let successMsg: string;

        if (entry.kind.toLowerCase() === "group") {
          const containerKind = mapGroupSlugToContainerKind(entry.slug);
          const pageContainers = page.topology?.containers ?? [];
          const existingContainers = new Set(pageContainers.map((c) => c.id));
          const { parentId, error } = resolveValidParentForContainer(
            containerKind,
            pageContainers,
            selectedContainerId
          );
          if (error) {
            showError(error);
            return;
          }
          const built = buildAddContainerTopologyPatch(
            cur.pageId,
            cur.revision,
            cur.topoFp,
            entry,
            existingContainers,
            parentId
          );
          payload = built.payload;
          addedType = "container";
          addedId = built.containerId;
          successMsg = `Added AWS container "${entry.name}" (${containerKind})${parentId ? ` inside "${parentId}"` : ""}.`;
        } else {
          const existing = new Set((page.topology?.nodes ?? []).map((n) => n.id));
          payload = buildAddCatalogNodeTopologyPatch(
            cur.pageId,
            cur.revision,
            cur.topoFp,
            entry,
            existing,
            null
          );
          const firstOp = payload.patch.operations[0];
          addedType = "node";
          addedId = firstOp && firstOp.op === "add_node" ? firstOp.node.id : "";
          successMsg = `Added AWS service "${entry.name}" via Rust TopologyPatch.`;
        }

        setBusy(true);
        try {
          const topoRes = await api.applyTopologyPatch(cur.docId, payload);
          let finalDoc = topoRes.document;
          let finalSummary = topoRes.summary;
          let finalTopoFp = topoRes.topology_fingerprint;
          let finalFullFp = topoRes.full_fingerprint;
          let finalLayout = topoRes.layouts[0] ?? null;

          // Place newly added icon/container right at the center of the user's current viewport
          // (works at any zoom level or pan position, with gentle anti-overlap nudge on rapid adds).
          const getCenter = viewportCenterRef.current;
          if (addedId && getCenter) {
            const center = getCenter();
            const renderedRect =
              addedType === "node"
                ? finalLayout?.nodes?.[addedId]?.body_rect
                : finalLayout?.containers?.[addedId]?.outer_rect;
            const elemW = renderedRect?.w ?? (addedType === "node" ? 72 : 320);
            const elemH = renderedRect?.h ?? (addedType === "node" ? 64 : 200);
            let targetX = Math.round(center.x - elemW / 2);
            let targetY = Math.round(center.y - elemH / 2);

            const occupied =
              addedType === "node"
                ? Object.entries(finalLayout?.nodes ?? {})
                    .filter(([nid]) => nid !== addedId)
                    .map(([, n]) => n.body_rect)
                : Object.entries(finalLayout?.containers ?? {})
                    .filter(([cid]) => cid !== addedId)
                    .map(([, c]) => c.outer_rect);
            for (let attempt = 0; attempt < 8; attempt += 1) {
              const collides = occupied.some(
                (r) => Math.abs(r.x - targetX) < 22 && Math.abs(r.y - targetY) < 22
              );
              if (!collides) break;
              targetX += 28;
              targetY += 28;
            }

            const pinPatch = buildBatchPinLayoutPatch(
              cur.pageId,
              finalSummary.document_revision,
              finalFullFp,
              [{ type: addedType, id: addedId, x: targetX, y: targetY }],
              `web-add-center-${Date.now()}`
            );
            const pinRes = await api.applyLayoutPatch(cur.docId, pinPatch);
            finalDoc = pinRes.document;
            finalSummary = pinRes.summary;
            finalTopoFp = pinRes.topology_fingerprint;
            finalFullFp = pinRes.full_fingerprint;
            finalLayout = pinRes.layouts[0] ?? finalLayout;
          }

          syncLatestDocState(
            cur.docId,
            finalDoc,
            finalSummary.document_revision,
            finalTopoFp,
            finalFullFp,
            finalLayout
          );
          setRedoStack([]);
          setActiveDoc(finalDoc);
          setRevision(finalSummary.document_revision);
          setTopoFp(finalTopoFp);
          setLayout(finalLayout);
          if (addedId) {
            setSelected({ type: addedType, id: addedId });
          }
          const [docs, vers] = await Promise.all([
            api.listDocuments(),
            api.listVersions(cur.docId)
          ]);
          setDocuments(docs);
          setVersions(vers);
          showInfo(successMsg);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      });
    },
    [api, selected, enqueueWrite, syncLatestDocState, showInfo, showError]
  );

  const handleQuickConnectService = useCallback(
    (sourceNodeId: string, direction: QuickConnectDirection, entry: CatalogIconEntry) => {
      void enqueueWrite(async () => {
        const cur = latestDocRef.current;
        const page = cur.doc?.pages?.[0];
        if (!cur.docId || !cur.doc || !page) return;
        const pageNodes = page.topology?.nodes ?? [];
        const pageEdges = page.topology?.edges ?? [];
        const sourceNode = pageNodes.find((n) => n.id === sourceNodeId);
        if (!sourceNode) return;

        const existingNodeIds = new Set(pageNodes.map((n) => n.id));
        const existingEdgeIds = new Set(pageEdges.map((e) => e.id));
        const sourceRect = cur.layout?.nodes?.[sourceNodeId]?.body_rect ?? null;
        const sourceWasPinned = Boolean(page.layout_overrides?.nodes?.[sourceNodeId]?.pinned);

        const { payload, newNodeId } = buildQuickConnectTopologyPatch(
          cur.pageId,
          cur.revision,
          cur.topoFp,
          sourceNodeId,
          entry,
          existingNodeIds,
          existingEdgeIds,
          sourceNode.parent ?? null
        );

        setBusy(true);
        try {
          let topoRes;
          try {
            topoRes = await api.applyTopologyPatch(cur.docId, payload);
          } catch (firstErr) {
            // If connecting from a Subnet/VPC-scoped node to a Regional/Global service (e.g. S3/CloudFront),
            // AWS validator rejects subnet parenting -> fall back cleanly to top-level parent.
            if (sourceNode.parent) {
              const fallbackBuilt = buildQuickConnectTopologyPatch(
                cur.pageId,
                cur.revision,
                cur.topoFp,
                sourceNodeId,
                entry,
                existingNodeIds,
                existingEdgeIds,
                null
              );
              topoRes = await api.applyTopologyPatch(cur.docId, fallbackBuilt.payload);
            } else {
              throw firstErr;
            }
          }
          let finalDoc = topoRes.document;
          let finalSummary = topoRes.summary;
          let finalTopoFp = topoRes.topology_fingerprint;
          let finalFullFp = topoRes.full_fingerprint;
          let finalLayout = topoRes.layouts[0] ?? null;

          if (sourceRect) {
            const targetPos = computeDirectionalPosition(sourceRect, direction);
            const pinItems: PinElementTarget[] = [
              { type: "node", id: newNodeId, x: targetPos.x, y: targetPos.y }
            ];
            if (!sourceWasPinned) {
              pinItems.push({
                type: "node",
                id: sourceNodeId,
                x: sourceRect.x,
                y: sourceRect.y
              });
            }
            const pinPatch = buildBatchPinLayoutPatch(
              cur.pageId,
              finalSummary.document_revision,
              finalFullFp,
              pinItems,
              `web-qconn-pin-${Date.now()}`
            );
            const pinRes = await api.applyLayoutPatch(cur.docId, pinPatch);
            finalDoc = pinRes.document;
            finalSummary = pinRes.summary;
            finalTopoFp = pinRes.topology_fingerprint;
            finalFullFp = pinRes.full_fingerprint;
            finalLayout = pinRes.layouts[0] ?? finalLayout;
          }

          syncLatestDocState(
            cur.docId,
            finalDoc,
            finalSummary.document_revision,
            finalTopoFp,
            finalFullFp,
            finalLayout
          );
          setRedoStack([]);
          setActiveDoc(finalDoc);
          setRevision(finalSummary.document_revision);
          setTopoFp(finalTopoFp);
          setLayout(finalLayout);
          setSelected({ type: "node", id: newNodeId });
          const [docs, vers] = await Promise.all([
            api.listDocuments(),
            api.listVersions(cur.docId)
          ]);
          setDocuments(docs);
          setVersions(vers);
          showInfo(`Connected "${sourceNode.label}" -> "${entry.name}".`);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      });
    },
    [api, enqueueWrite, syncLatestDocState, showInfo, showError]
  );

  const handleConnectNodes = useCallback(
    (sourceNodeId: string, targetNodeId: string) => {
      if (!sourceNodeId || !targetNodeId || sourceNodeId === targetNodeId) return;
      void enqueueTopologyMutation((cur) => {
        const page = cur.doc?.pages?.[0];
        if (!page) return null;
        const pageNodes = page.topology?.nodes ?? [];
        const pageEdges = page.topology?.edges ?? [];
        const srcNode = pageNodes.find((n) => n.id === sourceNodeId);
        const tgtNode = pageNodes.find((n) => n.id === targetNodeId);
        if (!srcNode || !tgtNode) return null;
        if (pageEdges.some((e) => e.from === sourceNodeId && e.to === targetNodeId)) {
          showInfo(`"${srcNode.label}" is already connected to "${tgtNode.label}".`);
          return null;
        }
        const existingEdgeIds = new Set(pageEdges.map((e) => e.id));
        const { payload } = buildConnectNodesTopologyPatch(
          cur.pageId,
          cur.revision,
          cur.topoFp,
          sourceNodeId,
          targetNodeId,
          existingEdgeIds
        );
        return {
          payload,
          successMsg: `Connected "${srcNode.label}" -> "${tgtNode.label}".`
        };
      });
    },
    [enqueueTopologyMutation, showInfo]
  );

  const handleAutoLayout = useCallback(() => {
    void enqueueWrite(async () => {
      const cur = latestDocRef.current;
      const page = cur.doc?.pages?.[0];
      if (!cur.docId || !cur.doc || !page) return;

      setBusy(true);
      try {
        let workingDoc = cur.doc;
        let workingRev = cur.revision;
        let workingTopoFp = cur.topoFp;

        // 1. Sync visual containment for BOTH nested containers and nodes (including already-parented nodes
        // dragged into Region / VPC / Subnet / Component Group or dragged back out) before Rust auto-layout.
        const plan = planVisualHierarchySync(
          page.topology?.containers ?? [],
          page.topology?.nodes ?? [],
          cur.layout
        );

        for (const cm of plan.containerMoves) {
          try {
            const cPatch = buildUpdateContainerTopologyPatch(
              cur.pageId,
              workingRev,
              workingTopoFp,
              cm.containerId,
              { parent: cm.parent }
            );
            const cRes = await api.applyTopologyPatch(cur.docId, cPatch);
            workingDoc = cRes.document;
            workingRev = cRes.summary.document_revision;
            workingTopoFp = cRes.topology_fingerprint;
          } catch {
            // Skip invalid container re-parenting per AWS hierarchy validator.
          }
        }

        if (plan.nodeMoves.length > 0) {
          const primaryMoves = plan.nodeMoves.map((m) => ({
            nodeId: m.nodeId,
            containerId: m.candidates[0]
          }));
          try {
            const batchPatch = buildAdoptContainedNodesTopologyPatch(
              cur.pageId,
              workingRev,
              workingTopoFp,
              primaryMoves
            );
            const batchRes = await api.applyTopologyPatch(cur.docId, batchPatch);
            workingDoc = batchRes.document;
            workingRev = batchRes.summary.document_revision;
            workingTopoFp = batchRes.topology_fingerprint;
          } catch {
            // Per-node fallback along enclosing chain [innermost -> ... -> outermost -> null] so one
            // scope-restricted service (e.g. S3 in a Subnet) never prevents other nodes from staying inside!
            for (const nm of plan.nodeMoves) {
              const curParent =
                workingDoc.pages?.[0]?.topology?.nodes?.find((n) => n.id === nm.nodeId)?.parent ?? null;
              for (const cand of nm.candidates) {
                if (cand === curParent) break;
                try {
                  const onePatch = buildAdoptContainedNodesTopologyPatch(
                    cur.pageId,
                    workingRev,
                    workingTopoFp,
                    [{ nodeId: nm.nodeId, containerId: cand }]
                  );
                  const oneRes = await api.applyTopologyPatch(cur.docId, onePatch);
                  workingDoc = oneRes.document;
                  workingRev = oneRes.summary.document_revision;
                  workingTopoFp = oneRes.topology_fingerprint;
                  break;
                } catch {
                  // Try next outer enclosing container.
                }
              }
            }
          }
        }

        // 2. Clear manual position/size overrides so Rust p2a-layout computes a clean Sugiyama compound layout.
        const targetPage = workingDoc.pages?.[0];
        const hasOverrides =
          Object.keys(targetPage?.layout_overrides?.nodes ?? {}).length > 0 ||
          Object.keys(targetPage?.layout_overrides?.containers ?? {}).length > 0 ||
          Object.keys(targetPage?.layout_overrides?.edges ?? {}).length > 0;

        if (hasOverrides && targetPage) {
          const cleanedPages = workingDoc.pages.map((p, idx) =>
            idx === 0
              ? {
                  ...p,
                  layout_overrides: {
                    ...(p.layout_overrides ?? {}),
                    containers: {},
                    nodes: {},
                    edges: {}
                  }
                }
              : p
          );
          const cleanedDoc: ArchitectureDocument = {
            ...workingDoc,
            document_revision: workingRev + 1,
            pages: cleanedPages
          };
          await api.saveDocument(cleanedDoc, workingRev, "Auto-layout diagram via Rust engine");
        }

        const layoutRes = await api.getLayout(cur.docId);
        const nextLayout = layoutRes.layouts[0] ?? null;
        const nextTopo = layoutRes.topology_fingerprint || nextLayout?.topology_fingerprint || "";
        const nextFull = layoutRes.full_fingerprint || nextLayout?.full_fingerprint || "";
        syncLatestDocState(
          cur.docId,
          layoutRes.document,
          layoutRes.document_revision,
          nextTopo,
          nextFull,
          nextLayout
        );
        setRedoStack([]);
        setActiveDoc(layoutRes.document);
        setRevision(layoutRes.document_revision);
        setTopoFp(nextTopo);
        setLayout(nextLayout);
        setFitSignal((s) => s + 1);
        const [docs, vers] = await Promise.all([
          api.listDocuments(),
          api.listVersions(cur.docId)
        ]);
        setDocuments(docs);
        setVersions(vers);
        showInfo("Auto-layout applied — diagram standardized cleanly.");
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    });
  }, [api, enqueueWrite, syncLatestDocState, showInfo, showError]);

  const handleUpdateNode = useCallback(
    (nodeId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) => {
      void enqueueTopologyMutation((cur) => ({
        payload: buildUpdateNodeTopologyPatch(cur.pageId, cur.revision, cur.topoFp, nodeId, changes),
        successMsg: `Saved changes to "${nodeId}".`
      }));
    },
    [enqueueTopologyMutation]
  );

  const handleUpdateContainer = useCallback(
    (
      containerId: string,
      changes: { label?: string; subtitle?: string | null; parent?: string | null }
    ) => {
      void enqueueTopologyMutation((cur) => ({
        payload: buildUpdateContainerTopologyPatch(
          cur.pageId,
          cur.revision,
          cur.topoFp,
          containerId,
          changes
        ),
        successMsg: `Saved changes to "${containerId}".`
      }));
    },
    [enqueueTopologyMutation]
  );

  const handleDeleteElement = useCallback(
    (type: "node" | "container", id: string) => {
      void enqueueTopologyMutation((cur) => ({
        payload: buildDeleteElementTopologyPatch(cur.pageId, cur.revision, cur.topoFp, type, id, true),
        successMsg: `Deleted ${type} "${id}".`,
        onBeforeApply: () => setSelected(null)
      }));
    },
    [enqueueTopologyMutation]
  );

  const handleDeleteElements = useCallback(
    (items: DeleteElementTarget[]) => {
      if (items.length === 0) return;
      void enqueueTopologyMutation((cur) => {
        const page = cur.doc?.pages?.[0];
        if (!page) return null;
        const payload = buildBatchDeleteElementsTopologyPatch(
          cur.pageId,
          cur.revision,
          cur.topoFp,
          items,
          page.topology?.containers ?? [],
          page.topology?.nodes ?? [],
          page.topology?.edges ?? [],
          true
        );
        const ops = payload.patch.operations;
        if (ops.length === 0) return null;
        const firstOp = ops[0];
        const label =
          ops.length === 1 && "id" in firstOp
            ? `Deleted ${firstOp.op.replace("delete_", "")} "${firstOp.id}" (saved).`
            : `Deleted ${ops.length} elements (saved).`;
        return {
          payload,
          successMsg: label,
          onBeforeApply: () => setSelected(null)
        };
      });
    },
    [enqueueTopologyMutation]
  );

  const handleRestoreVersion = useCallback(
    async (versionId: string, pushCurrentToRedo = false) => {
      if (!activeDocId) return;
      setBusy(true);
      try {
        const currentTopVersion = versions[0]?.version_id;
        await api.restoreVersion(activeDocId, versionId, revision);
        if (pushCurrentToRedo && currentTopVersion) {
          setRedoStack((prev) => [currentTopVersion, ...prev]);
        }
        await refreshAll(activeDocId);
        showInfo(`Restored snapshot ${versionId} as a new non-destructive revision.`);
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, activeDocId, revision, versions, refreshAll, showInfo, showError]
  );

  const canUndo = versions.length >= 2;
  const canRedo = redoStack.length > 0;

  const handleUndo = useCallback(() => {
    if (!canUndo) return;
    const prevVersion = versions[1];
    if (prevVersion) {
      void handleRestoreVersion(prevVersion.version_id, true);
    }
  }, [canUndo, versions, handleRestoreVersion]);

  const handleRedo = useCallback(() => {
    if (!canRedo) return;
    const [target, ...rest] = redoStack;
    setRedoStack(rest);
    if (target) {
      void handleRestoreVersion(target, false);
    }
  }, [canRedo, redoStack, handleRestoreVersion]);

  // Keyboard shortcuts: Ctrl+Z, Ctrl+Shift+Z, Ctrl+0 (fitView).
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT")) {
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
        e.preventDefault();
        if (e.shiftKey) {
          handleRedo();
        } else {
          handleUndo();
        }
      } else if ((e.ctrlKey || e.metaKey) && e.key === "0") {
        e.preventDefault();
        setFitSignal((s) => s + 1);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleUndo, handleRedo]);

  const handleRunAiProposal = useCallback(
    async (opts: {
      mode: AiMode;
      prompt: string;
      provider: string;
      model?: string;
      title?: string;
      requestId?: string;
      image?: AiImageAttachment | null;
    }) => {
      const reqId = opts.requestId || `web-ai-${Date.now()}`;
      aiRequestIdRef.current = reqId;
      setAiProgressEvents([]);
      setBusy(true);
      try {
        const selection =
          opts.mode === "patch" && selected
            ? selected.type === "node"
              ? { selected_nodes: [selected.id] }
              : { selected_containers: [selected.id] }
            : undefined;
        const res =
          opts.mode === "generate" || !activeDocId
            ? await api.generateAiArchitecture(opts.prompt, {
                provider: opts.provider,
                model: opts.model,
                documentTitle: opts.title,
                requestId: reqId,
                image: opts.image ?? null
              })
            : await api.proposeAiEdit(activeDocId, opts.prompt, opts.provider, opts.model, {
                requestId: reqId,
                selection,
                image: opts.image ?? null
              });
        const hasPreview = Boolean(
          (res.preview_layout ?? res.layout_preview) && res.proposed_document
        );
        setProposal(res);
        setVisualPreviewActive(hasPreview);
        if (hasPreview) {
          setFitSignal((s) => s + 1);
        }
        showInfo(`AI proposal "${res.proposal_id}" ready (${res.status}). Review diff before committing.`);
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, activeDocId, selected, showInfo, showError]
  );

  const handleApproveCommit = useCallback(async () => {
    if (!proposal) return;
    setBusy(true);
    try {
      const targetId = proposal.document_id ?? proposal.provenance.document_id ?? activeDocId;
      const res = await api.commitAiProposal(targetId, proposal);
      clearProposal();
      setRedoStack([]);
      await refreshAll(res.document.meta.id);
      setActiveTab("canvas");
      showInfo(`Approved & committed AI proposal to "${res.document.meta.title}" (rev ${res.document.document_revision}).`);
    } catch (err) {
      showError(err);
    } finally {
      setBusy(false);
    }
  }, [api, activeDocId, clearProposal, proposal, refreshAll, showInfo, showError]);

  const previewLayout = proposal?.preview_layout ?? proposal?.layout_preview ?? null;
  const isVisualPreview = Boolean(
    proposal && visualPreviewActive && previewLayout && proposal.proposed_document
  );
  const canCommitProposal =
    proposal !== null &&
    (proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval");
  const previewDiff = useMemo<PreviewDiffSets | undefined>(() => {
    if (!isVisualPreview || !proposal?.diff) return undefined;
    const d = proposal.diff;
    return {
      addedNodes: new Set(d.added_nodes ?? []),
      updatedNodes: new Set([...(d.updated_nodes ?? []), ...(d.moved_nodes ?? [])]),
      deletedNodes: new Set(d.deleted_nodes ?? []),
      addedContainers: new Set(d.added_containers ?? []),
      updatedContainers: new Set(d.updated_containers ?? []),
      deletedContainers: new Set(d.deleted_containers ?? []),
      addedEdges: new Set(d.added_edges ?? []),
      updatedEdges: new Set(d.updated_edges ?? []),
      deletedEdges: new Set(d.deleted_edges ?? [])
    };
  }, [isVisualPreview, proposal]);

  const handleExport = useCallback(
    async (format: ExportFormat, scale = 1.0) => {
      if (!activeDocId) return;
      setBusy(true);
      try {
        const artifact = await api.exportArtifact(activeDocId, format, { theme, scale });
        triggerArtifactDownload(activeDocId, artifact);
        showInfo(`Exported ${format.toUpperCase()} (${artifact.fidelity}) — downloaded file.`);
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, activeDocId, theme, showInfo, showError]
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
        setActiveTab("canvas");
        showInfo(`Saved discovered architecture "${saved.document.title}" (rev ${saved.document.document_revision}).`);
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, documents, refreshAll, showInfo, showError]
  );

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-slate-50 text-slate-900">
      <input
        ref={fileInputRef}
        type="file"
        accept=".yaml,.yml,.json,.drawio,.xml"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) void handleFileImport(f);
          e.target.value = "";
        }}
      />

      <TopToolbar
        documents={documents.filter((d) => !isExampleDocumentId(d.id))}
        activeDocId={activeDocId}
        activeDocTitle={activeDoc?.meta.title ?? ""}
        revision={revision}
        networkState={networkState}
        catalogMode={catalogMode}
        theme={theme}
        activeTab={activeTab}
        canUndo={canUndo}
        canRedo={canRedo}
        busy={busy}
        isExampleDoc={isExampleDocument(activeDoc)}
        onSelectDocument={(id) => void loadDocument(id)}
        onRenameDocument={(id, title) => void handleRenameDocument(id, title)}
        onCreateSample={(s, title) => void handleCreateSample(s, title)}
        onSaveCopy={() => void handleSaveCopy()}
        onTriggerImport={() => fileInputRef.current?.click()}
        onOpenAiGenerate={() => {
          setAiMode("generate");
          setAiDrawerOpen(true);
        }}
        onUndo={handleUndo}
        onRedo={handleRedo}
        onThemeChange={setTheme}
        onTabChange={(tab) => {
          setActiveTab(tab);
          if (tab !== "canvas") {
            setLeftPanel(null);
            setAiDrawerOpen(false);
          }
        }}
        onExport={(fmt, scale) => void handleExport(fmt, scale)}
        onOpenVersions={() => setVersionsOpen(true)}
        onToggleAiDrawer={() => setAiDrawerOpen((v) => !v)}
      />

      {/* Offline Local-First Notice */}
      {browserOffline ? (
        <div
          role="status"
          aria-live="polite"
          className="flex items-center justify-between border-b border-amber-200 bg-amber-50 px-4 py-1.5 text-xs text-amber-900"
        >
          <span className="flex items-center gap-1.5">
            <WifiOff className="h-3.5 w-3.5 shrink-0" />
            Browser offline — local Rust engine, canvas editing, validation and offline exports remain available.
          </span>
        </div>
      ) : null}

      {/* Error Alert Bar (only shown on actual errors; routine saves stay silent without shifting canvas) */}
      {banner?.kind === "error" ? (
        <div
          role="alert"
          aria-live="assertive"
          data-testid="status-banner"
          className="flex items-center justify-between border-b border-red-200 bg-red-50 px-4 py-1.5 text-xs text-red-900"
        >
          <div className="flex items-center gap-1.5">
            <AlertCircle className="h-3.5 w-3.5 shrink-0" />
            <span>{banner.text}</span>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={() => void refreshAll(activeDocId || undefined)}
              className="inline-flex items-center gap-1 rounded border border-red-300 bg-white px-2 py-0.5 text-[11px] font-semibold text-red-800 hover:bg-red-100"
            >
              <RefreshCw className="h-3 w-3" /> Retry
            </button>
            <button
              type="button"
              onClick={() => setBanner(null)}
              aria-label="Dismiss notification"
              className="rounded p-0.5 opacity-70 hover:opacity-100"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      ) : banner ? (
        <div role="status" aria-live="polite" data-testid="status-banner" className="sr-only">
          {banner.text}
        </div>
      ) : null}

      {/* Full-Bleed Workspace + Floating Left Tool Dock & Popover Drawers */}
      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <main
          aria-label="Architecture Workspace"
          data-topology-fingerprint={topoFp}
          data-document-revision={revision}
          className="relative min-w-0 flex-1 overflow-hidden"
        >
          {activeTab === "canvas" ? (
            <>
              <ArchitectureCanvas
                api={api}
                document={isVisualPreview ? proposal!.proposed_document! : activeDoc}
                layout={isVisualPreview ? previewLayout : layout}
                theme={theme}
                selected={selected}
                bottleneckNodeIds={bottleneckNodeIds}
                iconAssetBySlug={iconAssetBySlug}
                catalogEntries={catalogEntries}
                fitSignal={fitSignal}
                showMiniMap={showMiniMap}
                previewDiff={previewDiff}
                previewOverlay={
                  isVisualPreview
                    ? {
                        active: true,
                        summary: proposal?.diff?.patch_summary ?? proposal?.diff?.summary,
                        busy,
                        onApprove: canCommitProposal ? () => void handleApproveCommit() : undefined,
                        onDiscard: clearProposal
                      }
                    : undefined
                }
                viewportCenterRef={viewportCenterRef}
                onSelect={setSelected}
                onPinElements={(items) => void handlePinElements(items)}
                onDeleteElements={handleDeleteElements}
                onQuickConnectService={handleQuickConnectService}
                onConnectNodes={handleConnectNodes}
                onLoadSample={() => void handleCreateSample("aws_workload_discovery")}
                onImportFile={() => fileInputRef.current?.click()}
                onOpenAiGenerate={() => {
                  setAiMode("generate");
                  setAiDrawerOpen(true);
                }}
              />

              {/* Compact Left Floating Tool Dock */}
              <CanvasToolDock
                theme={theme}
                leftPanel={leftPanel}
                aiDrawerOpen={aiDrawerOpen}
                showMiniMap={showMiniMap}
                hasSelection={Boolean(selected)}
                hasActiveDoc={Boolean(activeDocId)}
                canUndo={canUndo}
                canRedo={canRedo}
                busy={busy}
                onToggleLeftPanel={(panel) =>
                  setLeftPanel((prev) => (prev === panel ? null : panel))
                }
                onToggleAiDrawer={() => setAiDrawerOpen((v) => !v)}
                onUndo={handleUndo}
                onRedo={handleRedo}
                onDeleteSelected={() => {
                  if (selected) {
                    handleDeleteElement(selected.type, selected.id);
                  }
                }}
                onAutoLayout={handleAutoLayout}
                onFitView={() => setFitSignal((s) => s + 1)}
                onToggleMiniMap={() => setShowMiniMap((v) => !v)}
                onToggleInspector={() => {
                  if (aiDrawerOpen) {
                    setAiDrawerOpen(false);
                    setSelected(null);
                  } else {
                    setAiDrawerOpen(true);
                  }
                }}
              />

              {/* Floating Left Drawer (AWS Catalog / Outline) */}
              {leftPanel ? (
                <aside
                  aria-label="AWS Catalog and Outline Drawer"
                  className="pointer-events-auto absolute top-3 bottom-3 left-[64px] z-30 flex w-72 flex-col overflow-hidden rounded-2xl border border-slate-200/90 bg-white/95 shadow-2xl backdrop-blur-md"
                >
                  <Suspense fallback={null}>
                    <CatalogSidebar
                      api={api}
                      document={activeDoc}
                      selected={selected}
                      busy={busy}
                      catalogRevision={catalogRevision}
                      activeTab={leftPanel}
                      onTabChange={(next) => setLeftPanel(next)}
                      onClose={() => setLeftPanel(null)}
                      onAddCatalogService={handleAddCatalogService}
                      onSelect={setSelected}
                      onSyncCatalog={handleSyncCatalog}
                    />
                  </Suspense>
                </aside>
              ) : null}
            </>
          ) : (
            <Suspense
              fallback={
                <div className="flex h-full items-center justify-center text-xs text-slate-500">
                  Loading workbench panel...
                </div>
              }
            >
              {activeTab === "findings" ? (
                <FindingsWorkbenchView
                  api={api}
                  docId={activeDocId}
                  onHighlightAffected={(ids) => setBottleneckNodeIds(new Set(ids))}
                  onJumpToCanvas={() => setActiveTab("canvas")}
                />
              ) : activeTab === "drift" ? (
                <DriftWorkbenchView api={api} docId={activeDocId} />
              ) : activeTab === "terraform" ? (
                <TerraformWorkbenchView api={api} docId={activeDocId} />
              ) : activeTab === "pricing" ? (
                <PricingWorkbenchView api={api} docId={activeDocId} />
              ) : activeTab === "simulation" ? (
                <SimulationWorkbenchView
                  api={api}
                  docId={activeDocId}
                  highlightedBottlenecks={bottleneckNodeIds}
                  onHighlightBottlenecks={(ids) => setBottleneckNodeIds(new Set(ids))}
                  onJumpToCanvas={() => setActiveTab("canvas")}
                />
              ) : (
                <DiscoveryWorkbenchView
                  api={api}
                  activeDocId={activeDocId}
                  onApproveDiscoveredDoc={handleApproveDiscoveredDoc}
                />
              )}
            </Suspense>
          )}
        </main>

        {/* Floating Right Drawer (Properties on selection + AI Architect on toggle) */}
        {aiDrawerOpen || (activeTab === "canvas" && selected) ? (
          <aside
            aria-label="Properties and AI Architect Drawer"
            className={`pointer-events-auto absolute top-3 right-3 z-30 flex w-80 flex-col overflow-hidden rounded-2xl border border-slate-200/90 bg-white/95 shadow-2xl backdrop-blur-md ${
              aiDrawerOpen ? "bottom-3" : "max-h-[calc(100%-24px)]"
            }`}
          >
            {activeTab === "canvas" && selected ? (
              <Suspense fallback={null}>
                <PropertiesPanel
                  document={activeDoc}
                  selected={selected}
                  busy={busy}
                  onClose={() => setSelected(null)}
                  onUpdateNode={handleUpdateNode}
                  onUpdateContainer={handleUpdateContainer}
                  onDelete={handleDeleteElement}
                />
              </Suspense>
            ) : null}
            {aiDrawerOpen ? (
              <Suspense fallback={null}>
                <AiAssistantDrawer
                  hasActiveDoc={Boolean(activeDocId)}
                  mode={aiMode}
                  byokStatus={byokStatus}
                  proposal={proposal}
                  visualPreviewActive={visualPreviewActive}
                  selected={selected}
                  progressEvents={aiProgressEvents}
                  busy={busy}
                  onModeChange={setAiMode}
                  onToggleVisualPreview={setVisualPreviewActive}
                  onRunProposal={(opts) => void handleRunAiProposal(opts)}
                  onApproveCommit={() => void handleApproveCommit()}
                  onDiscardProposal={clearProposal}
                  onSaveByok={async (provider: ByokProvider, key, baseUrl) => {
                    const updated =
                      baseUrl !== undefined
                        ? await api.setByokKey(provider, key, baseUrl)
                        : await api.setByokKey(provider, key);
                    setByokStatus(updated);
                  }}
                  onTestByok={(provider, model) => api.testByokProvider(provider, model)}
                  onClose={() => setAiDrawerOpen(false)}
                />
              </Suspense>
            ) : null}
          </aside>
        ) : null}
      </div>

      {versionsOpen ? (
        <Suspense fallback={null}>
          <VersionHistoryModal
            open={versionsOpen}
            versions={versions}
            currentRevision={revision}
            busy={busy}
            onClose={() => setVersionsOpen(false)}
            onRestore={(vid) => {
              setVersionsOpen(false);
              void handleRestoreVersion(vid, false);
            }}
          />
        </Suspense>
      ) : null}
    </div>
  );
};

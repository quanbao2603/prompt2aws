import React, { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, CheckCircle2, RefreshCw, WifiOff, X } from "lucide-react";

import { LocalCanvasApiClient, triggerArtifactDownload } from "./api/client";
import type {
  AiProposalDto,
  ArchitectureDocument,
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
  buildBatchDeleteElementsTopologyPatch,
  buildBatchPinLayoutPatch,
  buildDeleteElementTopologyPatch,
  buildUnpinLayoutPatch,
  buildUpdateContainerTopologyPatch,
  buildUpdateNodeTopologyPatch,
  mapGroupSlugToContainerKind,
  resolveValidParentForContainer,
  type DeleteElementTarget,
  type PinElementTarget
} from "./canvas/layoutAdapter";
import { AiAssistantDrawer, type AiMode } from "./components/AiAssistantDrawer";
import { ArchitectureCanvas, type SelectedElement } from "./components/ArchitectureCanvas";
import { CatalogSidebar } from "./components/CatalogSidebar";
import { TopToolbar } from "./components/TopToolbar";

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

function isExampleDocument(doc: ArchitectureDocument | null): boolean {
  if (!doc) return false;
  const tags = doc.meta.tags ?? [];
  if (tags.includes("user-project")) return false;
  if (tags.some((t) => t === "p2a-example" || t.startsWith("sample:"))) {
    return true;
  }
  const id = doc.meta.id;
  return (
    id.startsWith("golden_aws_workload_discovery") ||
    id.startsWith("golden_logical_architecture") ||
    id.startsWith("golden_shorthand") ||
    id.startsWith("sample_ha_three_tier") ||
    id.startsWith("sample_event_driven_eda")
  );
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
  const [fullFp, setFullFp] = useState<string>("");
  const [versions, setVersions] = useState<VersionSummary[]>([]);
  const [redoStack, setRedoStack] = useState<string[]>([]);

  const [theme, setTheme] = useState<ThemePreset>("aws_official");
  const [activeTab, setActiveTab] = useState<WorkbenchTab>("canvas");
  const [selected, setSelected] = useState<SelectedElement | null>(null);
  const [bottleneckNodeIds, setBottleneckNodeIds] = useState<ReadonlySet<string>>(new Set());
  const [iconAssetBySlug, setIconAssetBySlug] = useState<Record<string, string>>({});
  const [catalogRevision, setCatalogRevision] = useState(0);
  const [fitSignal, setFitSignal] = useState(0);

  const [aiMode, setAiMode] = useState<AiMode>("patch");
  const [aiDrawerOpen, setAiDrawerOpen] = useState(true);
  const [proposal, setProposal] = useState<AiProposalDto | null>(null);
  const [byokStatus, setByokStatus] = useState<ByokStatusMap>({
    openai: false,
    gemini: false,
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

  const loadDocument = useCallback(
    async (docId: string, opts?: { autoResetExample?: boolean }) => {
      if (!docId) {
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
        setDocuments(docs);
        setActiveDocId(docId);
        writeDocIdToHash(docId);
        setActiveDoc(resetRes.document);
        setRevision(resetRes.summary.document_revision);
        setTopoFp(resetRes.topology_fingerprint || resetRes.layouts[0]?.topology_fingerprint || "");
        setFullFp(resetRes.full_fingerprint || resetRes.layouts[0]?.full_fingerprint || "");
        setLayout(resetRes.layouts[0] ?? null);
        setVersions(vers);
        setSelected(null);
        setRedoStack([]);
        setFitSignal((s) => s + 1);
        showInfo(`Reset AWS example "${resetRes.summary.title}" to its original layout.`);
        return;
      }
      const vers = await api.listVersions(docId);
      setActiveDocId(docId);
      writeDocIdToHash(docId);
      setActiveDoc(layoutRes.document);
      setRevision(layoutRes.document_revision);
      setTopoFp(layoutRes.topology_fingerprint || layoutRes.layouts[0]?.topology_fingerprint || "");
      setFullFp(layoutRes.full_fingerprint || layoutRes.layouts[0]?.full_fingerprint || "");
      setLayout(layoutRes.layouts[0] ?? null);
      setVersions(vers);
      setSelected(null);
      setFitSignal((s) => s + 1);
    },
    [api, showInfo]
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

        if (catalog && catalog.asset_mode === "with-assets") {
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

        const hashDocId = readDocIdFromHash();
        const targetId =
          preferredDocId ??
          (activeDocId && docs.some((d) => d.id === activeDocId)
            ? activeDocId
            : hashDocId && docs.some((d) => d.id === hashDocId)
              ? hashDocId
              : docs[0]?.id ?? "");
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
    async (sampleId: SampleId) => {
      setBusy(true);
      try {
        const res = await api.createFromSample(sampleId);
        setRedoStack([]);
        setActiveDocId(res.summary.id);
        writeDocIdToHash(res.summary.id);
        setActiveDoc(res.document);
        setRevision(res.summary.document_revision);
        setTopoFp(res.topology_fingerprint);
        setFullFp(res.full_fingerprint);
        setLayout(res.layouts[0] ?? null);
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
    [api, showInfo, showError]
  );

  const handleSaveCopy = useCallback(async () => {
    if (!activeDocId) return;
    setBusy(true);
    try {
      const res = await api.saveCopy(activeDocId);
      setRedoStack([]);
      setActiveDocId(res.summary.id);
      writeDocIdToHash(res.summary.id);
      setActiveDoc(res.document);
      setRevision(res.summary.document_revision);
      setTopoFp(res.topology_fingerprint);
      setFullFp(res.full_fingerprint);
      setLayout(res.layouts[0] ?? null);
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
  }, [api, activeDocId, showInfo, showError]);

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
    async (items: PinElementTarget[]) => {
      if (!activeDocId || !layout || items.length === 0) return;
      setBusy(true);
      try {
        const reqId = `drag-${Date.now()}`;
        const payload = buildBatchPinLayoutPatch(
          layout.page_id,
          revision,
          fullFp || layout.full_fingerprint,
          items,
          reqId
        );
        const res = await api.applyLayoutPatch(activeDocId, payload);
        setRedoStack([]);
        setActiveDoc(res.document);
        setRevision(res.summary.document_revision);
        setTopoFp(res.topology_fingerprint);
        setFullFp(res.full_fingerprint);
        setLayout(res.layouts[0] ?? null);
        const vers = await api.listVersions(activeDocId);
        setVersions(vers);
        if (items.length === 1) {
          const one = items[0];
          showInfo(
            `Pinned ${one.type} "${one.id}" at (${Math.round(one.x)}, ${Math.round(one.y)}) — topology invariant preserved.`
          );
        } else {
          showInfo(`Pinned ${items.length} elements — topology invariant preserved.`);
        }
      } catch (err) {
        showError(err);
        // Rollback canvas positions from authoritative server state on CAS conflict.
        void loadDocument(activeDocId);
      } finally {
        setBusy(false);
      }
    },
    [api, activeDocId, layout, revision, fullFp, loadDocument, showInfo, showError]
  );

  const handleUnpin = useCallback(
    async (type: "node" | "container", id: string) => {
      if (!activeDocId || !layout) return;
      setBusy(true);
      try {
        const payload = buildUnpinLayoutPatch(
          layout.page_id,
          revision,
          fullFp || layout.full_fingerprint,
          type,
          id,
          `unpin-${Date.now()}`
        );
        const res = await api.applyLayoutPatch(activeDocId, payload);
        setActiveDoc(res.document);
        setRevision(res.summary.document_revision);
        setTopoFp(res.topology_fingerprint);
        setFullFp(res.full_fingerprint);
        setLayout(res.layouts[0] ?? null);
        const vers = await api.listVersions(activeDocId);
        setVersions(vers);
        showInfo(`Unpinned "${id}" — Rust auto-layout restored.`);
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, activeDocId, layout, revision, fullFp, showInfo, showError]
  );

  const applyTopologyUpdate = useCallback(
    async (payload: Parameters<LocalCanvasApiClient["applyTopologyPatch"]>[1], successMsg: string) => {
      if (!activeDocId) return;
      setBusy(true);
      try {
        const res = await api.applyTopologyPatch(activeDocId, payload);
        setRedoStack([]);
        setActiveDoc(res.document);
        setRevision(res.summary.document_revision);
        setTopoFp(res.topology_fingerprint);
        setFullFp(res.full_fingerprint);
        setLayout(res.layouts[0] ?? null);
        const [docs, vers] = await Promise.all([
          api.listDocuments(),
          api.listVersions(activeDocId)
        ]);
        setDocuments(docs);
        setVersions(vers);
        showInfo(successMsg);
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, activeDocId, showInfo, showError]
  );

  const handleAddCatalogService = useCallback(
    (entry: CatalogIconEntry) => {
      if (!activeDoc || !layout) return;
      const page = activeDoc.pages[0];
      if (!page) return;

      if (entry.kind.toLowerCase() === "group") {
        const containerKind = mapGroupSlugToContainerKind(entry.slug);
        const existingContainers = new Set(page.topology.containers.map((c) => c.id));
        const selectedContainerId = selected?.type === "container" ? selected.id : null;
        const { parentId, error } = resolveValidParentForContainer(
          containerKind,
          page.topology.containers,
          selectedContainerId
        );
        if (error) {
          showError(error);
          return;
        }
        const { payload, containerId } = buildAddContainerTopologyPatch(
          layout.page_id,
          revision,
          topoFp || layout.topology_fingerprint,
          entry,
          existingContainers,
          parentId
        );
        setSelected({ type: "container", id: containerId });
        void applyTopologyUpdate(
          payload,
          `Added AWS container "${entry.name}" (${containerKind})${parentId ? ` inside "${parentId}"` : ""}.`
        );
        return;
      }

      const existing = new Set(page.topology.nodes.map((n) => n.id));
      const parentId = selected?.type === "container" ? selected.id : null;
      const payload = buildAddCatalogNodeTopologyPatch(
        layout.page_id,
        revision,
        topoFp || layout.topology_fingerprint,
        entry,
        existing,
        parentId
      );
      void applyTopologyUpdate(payload, `Added AWS service "${entry.name}" via Rust TopologyPatch.`);
    },
    [activeDoc, layout, selected, revision, topoFp, applyTopologyUpdate, showError]
  );

  const handleUpdateNode = useCallback(
    (nodeId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) => {
      if (!layout) return;
      const payload = buildUpdateNodeTopologyPatch(
        layout.page_id,
        revision,
        topoFp || layout.topology_fingerprint,
        nodeId,
        changes
      );
      void applyTopologyUpdate(payload, `Updated node "${nodeId}".`);
    },
    [layout, revision, topoFp, applyTopologyUpdate]
  );

  const handleUpdateContainer = useCallback(
    (
      containerId: string,
      changes: { label?: string; subtitle?: string | null; parent?: string | null }
    ) => {
      if (!layout) return;
      const payload = buildUpdateContainerTopologyPatch(
        layout.page_id,
        revision,
        topoFp || layout.topology_fingerprint,
        containerId,
        changes
      );
      void applyTopologyUpdate(payload, `Updated container "${containerId}".`);
    },
    [layout, revision, topoFp, applyTopologyUpdate]
  );

  const handleDeleteElement = useCallback(
    (type: "node" | "container", id: string) => {
      if (!layout) return;
      const payload = buildDeleteElementTopologyPatch(
        layout.page_id,
        revision,
        topoFp || layout.topology_fingerprint,
        type,
        id,
        true
      );
      setSelected(null);
      void applyTopologyUpdate(payload, `Deleted ${type} "${id}".`);
    },
    [layout, revision, topoFp, applyTopologyUpdate]
  );

  const handleDeleteElements = useCallback(
    (items: DeleteElementTarget[]) => {
      if (!activeDoc || !layout || items.length === 0) return;
      const page = activeDoc.pages[0];
      if (!page) return;
      const payload = buildBatchDeleteElementsTopologyPatch(
        layout.page_id,
        revision,
        topoFp || layout.topology_fingerprint,
        items,
        page.topology.containers,
        page.topology.nodes,
        page.topology.edges,
        true
      );
      const ops = payload.patch.operations;
      if (ops.length === 0) return;
      setSelected(null);
      const firstOp = ops[0];
      const label =
        ops.length === 1 && "id" in firstOp
          ? `Deleted ${firstOp.op.replace("delete_", "")} "${firstOp.id}" (saved).`
          : `Deleted ${ops.length} elements (saved).`;
      void applyTopologyUpdate(payload, label);
    },
    [activeDoc, layout, revision, topoFp, applyTopologyUpdate]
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
    async (opts: { mode: AiMode; prompt: string; provider: string; model?: string; title?: string }) => {
      setBusy(true);
      try {
        const res =
          opts.mode === "generate" || !activeDocId
            ? await api.generateAiArchitecture(opts.prompt, {
                provider: opts.provider,
                model: opts.model,
                documentTitle: opts.title
              })
            : await api.proposeAiEdit(activeDocId, opts.prompt, opts.provider, opts.model);
        setProposal(res);
        showInfo(`AI proposal "${res.proposal_id}" ready (${res.status}). Review diff before committing.`);
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    },
    [api, activeDocId, showInfo, showError]
  );

  const handleApproveCommit = useCallback(async () => {
    if (!proposal) return;
    setBusy(true);
    try {
      const targetId = proposal.document_id ?? proposal.provenance.document_id ?? activeDocId;
      const res = await api.commitAiProposal(targetId, proposal);
      setProposal(null);
      setRedoStack([]);
      await refreshAll(res.document.meta.id);
      setActiveTab("canvas");
      showInfo(`Approved & committed AI proposal to "${res.document.meta.title}" (rev ${res.document.document_revision}).`);
    } catch (err) {
      showError(err);
    } finally {
      setBusy(false);
    }
  }, [api, activeDocId, proposal, refreshAll, showInfo, showError]);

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
        documents={documents}
        activeDocId={activeDocId}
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
        onCreateSample={(s) => void handleCreateSample(s)}
        onSaveCopy={() => void handleSaveCopy()}
        onTriggerImport={() => fileInputRef.current?.click()}
        onOpenAiGenerate={() => {
          setAiMode("generate");
          setAiDrawerOpen(true);
        }}
        onUndo={handleUndo}
        onRedo={handleRedo}
        onThemeChange={setTheme}
        onTabChange={setActiveTab}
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

      {/* Notification Banner */}
      {banner ? (
        <div
          role={banner.kind === "error" ? "alert" : "status"}
          aria-live={banner.kind === "error" ? "assertive" : "polite"}
          data-testid="status-banner"
          className={`flex items-center justify-between px-4 py-1.5 text-xs ${
            banner.kind === "error"
              ? "border-b border-red-200 bg-red-50 text-red-900"
              : "border-b border-emerald-200 bg-emerald-50 text-emerald-900"
          }`}
        >
          <div className="flex items-center gap-1.5">
            {banner.kind === "error" ? (
              <AlertCircle className="h-3.5 w-3.5 shrink-0" />
            ) : (
              <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
            )}
            <span>{banner.text}</span>
          </div>
          <div className="flex items-center gap-1.5">
            {banner.kind === "error" ? (
              <button
                type="button"
                onClick={() => void refreshAll(activeDocId || undefined)}
                className="inline-flex items-center gap-1 rounded border border-red-300 bg-white px-2 py-0.5 text-[11px] font-semibold text-red-800 hover:bg-red-100"
              >
                <RefreshCw className="h-3 w-3" /> Retry
              </button>
            ) : null}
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
      ) : null}

      {/* Main 3-pane Workspace */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        {activeTab === "canvas" ? (
          <CatalogSidebar
            api={api}
            document={activeDoc}
            selected={selected}
            busy={busy}
            catalogRevision={catalogRevision}
            onAddCatalogService={handleAddCatalogService}
            onSelect={setSelected}
            onSyncCatalog={handleSyncCatalog}
          />
        ) : null}

        <main
          aria-label="Architecture Workspace"
          data-topology-fingerprint={topoFp}
          data-document-revision={revision}
          className="relative min-w-0 flex-1 overflow-hidden"
        >
          {activeTab === "canvas" ? (
            <ArchitectureCanvas
              api={api}
              document={activeDoc}
              layout={layout}
              theme={theme}
              selected={selected}
              bottleneckNodeIds={bottleneckNodeIds}
              iconAssetBySlug={iconAssetBySlug}
              fitSignal={fitSignal}
              onSelect={setSelected}
              onPinElements={(items) => void handlePinElements(items)}
              onDeleteElements={handleDeleteElements}
              onLoadSample={() => void handleCreateSample("aws_workload_discovery")}
              onImportFile={() => fileInputRef.current?.click()}
              onOpenAiGenerate={() => {
                setAiMode("generate");
                setAiDrawerOpen(true);
              }}
            />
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

        {aiDrawerOpen ? (
          <aside className="flex w-80 shrink-0 flex-col border-l border-slate-200 bg-white">
            {selected ? (
              <Suspense fallback={null}>
                <PropertiesPanel
                  document={activeDoc}
                  selected={selected}
                  busy={busy}
                  onClose={() => setSelected(null)}
                  onUpdateNode={handleUpdateNode}
                  onUpdateContainer={handleUpdateContainer}
                  onUnpin={(t, id) => void handleUnpin(t, id)}
                  onDelete={handleDeleteElement}
                />
              </Suspense>
            ) : null}
            <AiAssistantDrawer
              hasActiveDoc={Boolean(activeDocId)}
              mode={aiMode}
              byokStatus={byokStatus}
              proposal={proposal}
              busy={busy}
              onModeChange={setAiMode}
              onRunProposal={(opts) => void handleRunAiProposal(opts)}
              onApproveCommit={() => void handleApproveCommit()}
              onDiscardProposal={() => setProposal(null)}
              onSaveByok={async (provider, key) => {
                const updated = await api.setByokKey(provider, key);
                setByokStatus(updated);
              }}
            />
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

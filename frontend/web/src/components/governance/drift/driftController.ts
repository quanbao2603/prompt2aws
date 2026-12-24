/**
 * State and action controller for `DriftView` (paste/workspace/cloud compare, file upload,
 * sync apply, diagram linking, and page-scope reset).
 * Lowercase `drift*` filename keeps this helper inside the `workbench-drift` Vite chunk.
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { DocumentApiPort, GovernanceApiPort, WorkbenchApiPort } from "../../../api/client";
import { ALLOWED_DRIFT_IAC_EXTS, MAX_IAC_FILE_BYTES } from "../../../api/limits";
import type { ArchitectureDocument, DriftCompareCloudRequest, DriftCompareResponse } from "../../../api/types";
import { useDocumentPageScope, useWorkbenchTask } from "../../workbench/WorkbenchShared";
import {
  buildCloudCompareRequest,
  defaultDriftCloudForm,
  type DriftCloudFormState
} from "./DriftLiveCloudPanel";
import type { LeftSourceTab } from "./DriftSourcePanel";
import { SAMPLE_CFN, SAMPLE_TF, buildLinkMatchesPatch, groupLinksByPage, inferIacKind, normalizeUiIacKind, type LinkTargetInput, type UiIacKind } from "./driftHelpers";
import { useDriftWorkspaceFiles } from "./driftWorkspace";

export type DriftViewApi = GovernanceApiPort &
  Partial<Pick<WorkbenchApiPort, "getDiscoveryTargets">> &
  Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;

type LastCompareMode =
  | { kind: "content" }
  | { kind: "workspace"; relPath: string }
  | { kind: "cloud"; req: DriftCompareCloudRequest };

export interface DriftControllerInput {
  api: DriftViewApi;
  docId: string;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  topologyFingerprint?: string;
  onSelectPage?: (pageId: string) => void;
  onDocMutated?: () => Promise<void> | void;
}

export function useDriftController({
  api,
  docId,
  activePageId,
  document,
  topologyFingerprint,
  onSelectPage,
  onDocMutated
}: DriftControllerInput) {
  const pages = document?.pages ?? [];
  const [leftTab, setLeftTab] = useState<LeftSourceTab>("paste");
  const [sourceKind, setSourceKind] = useState<UiIacKind>("terraform");
  const [policy, setPolicy] = useState("manual_approval_merge");
  const [content, setContent] = useState(SAMPLE_TF);
  const [sourceOrigin, setSourceOrigin] = useState("Sample template");
  const [workspaceContent, setWorkspaceContent] = useState("");
  const [workspaceKind, setWorkspaceKind] = useState<UiIacKind>("terraform");
  const [workspaceLoading, setWorkspaceLoading] = useState(false);
  const [cloudForm, setCloudForm] = useState<DriftCloudFormState>(defaultDriftCloudForm);
  const [compareResp, setCompareResp] = useState<DriftCompareResponse | null>(null);
  const [previewMode, setPreviewMode] = useState<"drift" | "iac_to_diagram" | "diagram_to_iac">("drift");
  const [appliedProposalId, setAppliedProposalId] = useState<string | null>(null);
  const [pendingTemplateKind, setPendingTemplateKind] = useState<UiIacKind | null>(null);
  const [linkingBusy, setLinkingBusy] = useState(false);
  const { busy: loading, error, setError, notice, setNotice, run: runAction } = useWorkbenchTask();
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const lastCompareRef = useRef<LastCompareMode>({ kind: "content" });
  const { workspaceFiles, selectedPath, setSelectedPath } = useDriftWorkspaceFiles(
    api.listWorkspaceIacFiles,
    docId
  );

  const clearCompare = () => {
    setCompareResp(null);
    setAppliedProposalId(null);
    setError(null);
    setNotice(null);
  };
  const { selectedPageId, effectivePageId, selectPageScope } = useDocumentPageScope(
    docId,
    activePageId,
    pages,
    clearCompare
  );

  useEffect(() => {
    clearCompare();
    setPendingTemplateKind(null);
    setPreviewMode("drift");
  }, [docId, setError, setNotice]);

  const handlePageScopeChange = (next: string) => {
    selectPageScope(next);
    if (next) onSelectPage?.(next);
  };

  useEffect(() => {
    if (leftTab !== "workspace" || !selectedPath || !api.readWorkspaceIacFile) return undefined;
    let active = true;
    setWorkspaceLoading(true);
    void api.readWorkspaceIacFile(selectedPath).then(
      (res) => {
        if (!active) return;
        setWorkspaceContent(res.content);
        setWorkspaceKind(normalizeUiIacKind(res.source_kind || inferIacKind(selectedPath)));
        setWorkspaceLoading(false);
      },
      () => {
        if (!active) return;
        setWorkspaceContent("");
        setWorkspaceLoading(false);
      }
    );
    return () => { active = false; };
  }, [api, leftTab, selectedPath]);

  const runContentCompare = useCallback(
    (nextContent = content, nextKind: UiIacKind = sourceKind, nextPolicy = policy) => {
      if (!docId || !nextContent.trim()) return;
      lastCompareRef.current = { kind: "content" };
      void runAction(async () => {
        setCompareResp(
          await api.compareDrift(docId, {
            source_kind: nextKind,
            source_id: `web-${nextKind}`,
            content: nextContent,
            policy: nextPolicy,
            ...(effectivePageId ? { page_id: effectivePageId } : {})
          })
        );
        setAppliedProposalId(null);
      });
    },
    [api, content, docId, effectivePageId, policy, runAction, sourceKind]
  );

  const runWorkspaceCompare = useCallback(
    (relPath = selectedPath, nextPolicy = policy) => {
      if (!docId || !relPath) return;
      lastCompareRef.current = { kind: "workspace", relPath };
      const fallbackKind = inferIacKind(relPath);
      void runAction(async () => {
        const resp = await api.compareDriftPath(docId, {
          rel_path: relPath,
          source_kind: fallbackKind,
          policy: nextPolicy,
          ...(effectivePageId ? { page_id: effectivePageId } : {})
        });
        setCompareResp(resp);
        setAppliedProposalId(null);
        if (typeof resp.source_content === "string") {
          setWorkspaceContent(resp.source_content);
          setWorkspaceKind(normalizeUiIacKind(resp.source_kind ?? fallbackKind));
        }
      });
    },
    [api, docId, effectivePageId, policy, runAction, selectedPath]
  );

  const runCloudCompare = useCallback(
    (req: DriftCompareCloudRequest) => {
      if (!docId || !api.compareDriftCloud) return;
      lastCompareRef.current = { kind: "cloud", req };
      void runAction(async () => {
        setCompareResp(
          await api.compareDriftCloud!(
            docId,
            effectivePageId ? { ...req, page_id: effectivePageId } : req
          )
        );
        setAppliedProposalId(null);
        setPreviewMode("drift");
      });
    },
    [api, docId, effectivePageId, runAction]
  );

  const handleFileUpload = (file: File | null | undefined) => {
    setError(null);
    setNotice(null);
    if (!file) return;
    if (!ALLOWED_DRIFT_IAC_EXTS.some((ext) => file.name.toLowerCase().endsWith(ext))) {
      return setError(`Unsupported file (${ALLOWED_DRIFT_IAC_EXTS.join(", ")}).`);
    }
    if (file.size > MAX_IAC_FILE_BYTES) {
      return setError(`File exceeds ${Math.round(MAX_IAC_FILE_BYTES / 1024)} KiB.`);
    }
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        setLeftTab("paste");
        setSourceKind(inferIacKind(file.name));
        setContent(reader.result);
        setSourceOrigin(`Uploaded: ${file.name}`);
        setPendingTemplateKind(null);
        setNotice(`Loaded "${file.name}" (${file.size} B).`);
      }
    };
    reader.onerror = () => setError("Failed to read file.");
    reader.readAsText(file);
  };

  const handleApplySync = (direction: "iac_to_diagram" | "diagram_to_iac") => {
    if (!compareResp || !document) return;
    const token = compareResp.approval_token;
    if (!token) return setError("Missing approval_token.");
    const proposalId =
      compareResp.proposal_id ??
      (direction === "iac_to_diagram"
        ? compareResp.comparison.source_to_diagram_proposal.proposal_id
        : compareResp.comparison.diagram_to_iac_proposal.proposal_id);
    if (appliedProposalId === proposalId) return;
    const baseFp =
      compareResp.base_topology_fingerprint ??
      topologyFingerprint ??
      compareResp.comparison.drift.diagram_topology_fingerprint;
    void runAction(async () => {
      const applied = await api.applyDriftSync(docId, {
        direction,
        proposal_id: proposalId,
        expected_document_revision: document.document_revision,
        base_topology_fingerprint: baseFp,
        approval_token: token,
        request_id: `web-sync-${Date.now()}`,
        ...(direction === "diagram_to_iac" && selectedPath ? { target_rel_path: selectedPath } : {})
      });
      setAppliedProposalId(proposalId);
      const written = applied.written_path ?? applied.outcome?.written_files?.[0];
      setNotice(
        direction === "diagram_to_iac"
          ? `Synced Diagram -> IaC${written ? ` (${written})` : ""}.`
          : "Synced IaC -> Diagram."
      );
      if (direction === "iac_to_diagram") await onDocMutated?.();
    });
  };

  const handleLinkMatches = async (links: LinkTargetInput[]) => {
    if (!document || !api.applyTopologyPatch || links.length === 0) return;
    const baseFp =
      compareResp?.base_topology_fingerprint ??
      topologyFingerprint ??
      compareResp?.comparison.drift.diagram_topology_fingerprint ??
      "";
    setLinkingBusy(true);
    setError(null);
    try {
      let baseDoc = document;
      let fp = baseFp;
      for (const group of groupLinksByPage(document, links, effectivePageId)) {
        const res = await api.applyTopologyPatch(
          docId,
          buildLinkMatchesPatch(baseDoc, fp, group.links, group.pageId)
        );
        if (res?.document) {
          baseDoc = res.document;
          fp = res.topology_fingerprint ?? fp;
        }
      }
      await onDocMutated?.();
      const last = lastCompareRef.current;
      if (last.kind === "workspace") runWorkspaceCompare(last.relPath);
      else if (last.kind === "cloud") runCloudCompare(last.req);
      else runContentCompare();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Failed to link diagram elements.");
    } finally {
      setLinkingBusy(false);
    }
  };

  const handleSourceKindChange = (next: UiIacKind) => {
    const trimmed = content.trim();
    const isDefaultOrEmpty = !trimmed || content === SAMPLE_TF || content === SAMPLE_CFN;
    setSourceKind(next);
    if (isDefaultOrEmpty) {
      setContent(next === "cloudformation" ? SAMPLE_CFN : SAMPLE_TF);
      setSourceOrigin("Sample template");
      setPendingTemplateKind(null);
    } else {
      setPendingTemplateKind(next);
    }
  };

  const handleRunPrimaryCompare = () => {
    if (leftTab === "workspace") runWorkspaceCompare();
    else if (leftTab === "cloud") runCloudCompare(buildCloudCompareRequest(cloudForm, policy));
    else runContentCompare();
  };

  const rerunLastCompare = () => {
    const last = lastCompareRef.current;
    if (last.kind === "workspace") runWorkspaceCompare(last.relPath);
    else if (last.kind === "cloud") runCloudCompare(last.req);
    else runContentCompare();
  };

  return {
    pages,
    leftTab, setLeftTab,
    sourceKind, setSourceKind,
    policy, setPolicy,
    content, setContent,
    sourceOrigin, setSourceOrigin,
    workspaceContent, workspaceKind,
    workspaceLoading, workspaceFiles, selectedPath, setSelectedPath,
    cloudForm, setCloudForm,
    compareResp, setCompareResp,
    previewMode, setPreviewMode,
    appliedProposalId,
    pendingTemplateKind, setPendingTemplateKind,
    linkingBusy,
    loading, error, setError, notice, setNotice,
    fileInputRef,
    selectedPageId, effectivePageId, handlePageScopeChange,
    runContentCompare, runWorkspaceCompare, runCloudCompare,
    handleFileUpload, handleApplySync, handleLinkMatches,
    handleSourceKindChange, handleRunPrimaryCompare, rerunLastCompare
  };
}

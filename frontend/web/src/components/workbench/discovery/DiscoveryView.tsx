import React, { useEffect, useMemo, useState } from "react";

import type { WorkbenchApiPort } from "../../../api/client";
import type {
  ArchitectureDocument,
  DiscoveryPreviewResponse,
  DiscoveryTargetInfo,
  DiscoveryTargetName,
  DiscoveryTargetsResponse,
  DocumentSummary
} from "../../../api/types";
import { IcoCloud } from "../../SvgIcon";
import { DiscoveryControlsCard, DISCOVERY_NEW_PAGE_SENTINEL } from "./DiscoveryControlsCard";
import { DiscoveryResultsPanel, type DiscoveryStatusFilter } from "./DiscoveryResultsPanel";
import { errMsg, JsonDownloadBtn, useWorkbenchTask, WorkbenchError } from "../WorkbenchShared";

export interface DiscoveryViewProps {
  api: WorkbenchApiPort;
  activeDocId: string;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  documents?: DocumentSummary[];
  onOpenAwsImport?: () => void;
  onApproveDiscoveredDoc: (doc: ArchitectureDocument) => Promise<boolean | void>;
  onPreviewOnCanvas?: (preview: DiscoveryPreviewResponse) => void;
}

const mkTarget = (target: string, kind: string, available = true, unavailable_reason?: string): DiscoveryTargetInfo =>
  ({ target, kind, available, supports_local: kind !== "aws_live", capabilities: {}, unavailable_reason });

const DEFAULT_TARGETS: DiscoveryTargetInfo[] = [
  ...["mock", "ministack", "ministack-live"].map((t) => mkTarget(t, t === "mock" ? "mock" : "ministack")),
  mkTarget("aws-live", "aws_live", false, "Metadata unavailable")
];

function allocateUniqueDocId(baseId: string, region: string, docs?: DocumentSummary[]): string {
  if (!docs || docs.length === 0) return baseId;
  const used = new Set(docs.map((d) => d.id));
  if (!used.has(baseId)) return baseId;
  const prefix = `discovered_${region.replace(/[^a-zA-Z0-9]+/g, "_")}`;
  for (let idx = 2; idx <= 10_000; idx += 1) {
    const cand = `${prefix}_${idx}`;
    if (!used.has(cand)) return cand;
  }
  return `${baseId}_${Date.now()}`;
}

export const DiscoveryWorkbenchView: React.FC<DiscoveryViewProps> = ({
  api,
  activeDocId,
  activePageId,
  document,
  documents,
  onOpenAwsImport,
  onApproveDiscoveredDoc,
  onPreviewOnCanvas
}) => {
  const [targetsInfo, setTargetsInfo] = useState<DiscoveryTargetsResponse | null>(null);
  const [targetsError, setTargetsError] = useState<string | null>(null);
  const [target, setTarget] = useState<DiscoveryTargetName>("mock");
  const [profile, setProfile] = useState("");
  const [ministackEndpoint, setMinistackEndpoint] = useState("");
  const [requestedServices, setRequestedServices] = useState("");
  const [region, setRegion] = useState("us-east-1");
  const [mergeActive, setMergeActive] = useState(false);
  const pages = useMemo(() => document?.pages ?? [], [document]);
  const [mergePageId, setMergePageId] = useState<string>(
    activePageId || pages[0]?.id || DISCOVERY_NEW_PAGE_SENTINEL
  );
  const [awsSessionId, setAwsSessionId] = useState("");
  const [awsSessionLabel, setAwsSessionLabel] = useState("");
  const [preview, setPreview] = useState<DiscoveryPreviewResponse | null>(null);
  const [resultTab, setResultTab] = useState<"resources" | "capabilities">("resources");
  const [resFilter, setResFilter] = useState("");
  const [statusFilter, setStatusFilter] = useState<DiscoveryStatusFilter>("all");
  const [customTitle, setCustomTitle] = useState("");
  const { busy, error, setError, run: runTask } = useWorkbenchTask();

  useEffect(() => {
    let active = true;
    void api.getDiscoveryTargets()
      .then((res) => {
        if (!active) return;
        setTargetsInfo(res);
        setTargetsError(null);
        if (res.aws_profiles?.length) setProfile((p) => (p && res.aws_profiles.includes(p) ? p : res.aws_profiles[0]));
      })
      .catch((err: unknown) => active && setTargetsError(errMsg(err)));
    return () => { active = false; };
  }, [api]);

  // Reset preview cleanly when switching to a different active project.
  useEffect(() => {
    setPreview(null);
    setResFilter("");
    setStatusFilter("all");
    setCustomTitle("");
    setError(null);
  }, [activeDocId, setError]);

  useEffect(() => {
    setMergePageId(activePageId || pages[0]?.id || DISCOVERY_NEW_PAGE_SENTINEL);
  }, [activeDocId, activePageId, pages]);

  const targets = targetsInfo?.targets?.length ? targetsInfo.targets : DEFAULT_TARGETS;
  const selectedTargetInfo = targets.find((t) => t.target === target);
  const awsTargetInfo = targets.find((t) => t.target === "aws-live");
  const awsProfiles = targetsInfo?.aws_profiles ?? [];

  const discoverableServices = useMemo(
    () => Object.entries(selectedTargetInfo?.capabilities ?? {})
      .filter(([, c]) => c.can_discover)
      .map(([k]) => k)
      .sort(),
    [selectedTargetInfo]
  );
  const activeServiceSet = useMemo(
    () => new Set(requestedServices.split(",").map((s) => s.trim().toLowerCase()).filter(Boolean)),
    [requestedServices]
  );

  const toggleService = (svc: string) => {
    const next = new Set(activeServiceSet);
    if (next.has(svc)) next.delete(svc);
    else next.add(svc);
    setRequestedServices(Array.from(next).join(","));
  };

  const runDiscovery = (targetOverride?: DiscoveryTargetName) =>
    runTask(async () => {
      const tgt = targetOverride ?? target;
      const services = requestedServices.split(",").map((s) => s.trim()).filter(Boolean);
      const result = await api.runDiscoveryPreview({
        target: tgt,
        region: region.trim() || "us-east-1",
        profile: tgt === "aws-live" && profile ? profile : undefined,
        awsSessionId: tgt === "aws-live" && awsSessionId ? awsSessionId : undefined,
        ministackEndpoint:
          (tgt === "ministack" || tgt === "ministack-live") && ministackEndpoint.trim()
            ? ministackEndpoint.trim()
            : undefined,
        requestedServices: services.length ? services : undefined,
        mergeIntoDocumentId: mergeActive && activeDocId ? activeDocId : undefined,
        mergePageId: mergeActive && activeDocId ? mergePageId : undefined
      });
      setPreview(result);
      setCustomTitle(result.proposed_document.meta.title);
      setResFilter("");
      setStatusFilter("all");
    });

  const handleApprove = async () => {
    if (!preview) return;
    const trimmedTitle = customTitle.trim();
    const defaultTitle = preview.proposed_document.meta.title;
    const titleChanged = Boolean(trimmedTitle && trimmedTitle !== defaultTitle);
    const proposedId = preview.proposed_document.meta.id;
    const idCollides = Boolean(!mergeActive && documents?.some((d) => d.id === proposedId));
    const docToSave =
      titleChanged || idCollides
        ? {
            ...preview.proposed_document,
            meta: {
              ...preview.proposed_document.meta,
              id: mergeActive ? proposedId : allocateUniqueDocId(proposedId, preview.provenance.region || region, documents),
              title: trimmedTitle || defaultTitle
            }
          }
        : preview.proposed_document;
    await onApproveDiscoveredDoc(docToSave);
  };

  return (
    <div className="p2a-view" data-testid="discovery-workbench">
      <DiscoveryControlsCard
        api={api}
        targets={targets}
        targetsInfo={targetsInfo}
        targetsError={targetsError}
        onDismissTargetsError={() => setTargetsError(null)}
        target={target}
        onTargetChange={(next) => { setTarget(next); setPreview(null); setError(null); }}
        profile={profile}
        onProfileChange={setProfile}
        awsProfiles={awsProfiles}
        ministackEndpoint={ministackEndpoint}
        onMinistackEndpointChange={setMinistackEndpoint}
        region={region}
        onRegionChange={setRegion}
        requestedServices={requestedServices}
        onRequestedServicesChange={setRequestedServices}
        activeServiceSet={activeServiceSet}
        discoverableServices={discoverableServices}
        onToggleService={toggleService}
        onClearServices={() => setRequestedServices("")}
        busy={busy}
        selectedTargetInfo={selectedTargetInfo}
        awsTargetInfo={awsTargetInfo}
        activeDocId={activeDocId}
        pages={pages}
        mergeActive={mergeActive}
        onMergeActiveChange={setMergeActive}
        mergePageId={mergePageId}
        onMergePageIdChange={setMergePageId}
        awsSessionId={awsSessionId}
        onAwsSessionIdChange={(sid, label) => { setAwsSessionId(sid); setAwsSessionLabel(label ?? ""); }}
        onOpenAwsImport={onOpenAwsImport}
        onRun={() => void runDiscovery()}
        onQuickMockRun={() => { setTarget("mock"); void runDiscovery("mock"); }}
      />

      {awsSessionLabel ? (
        <div className="mb-3 inline-flex items-center gap-2 rounded-md border p2a-bdr p2a-bg-s px-2.5 py-1 p2a-xs p2a-sub">
          Active AWS SSO session: <strong className="font-mono p2a-tok">{awsSessionLabel}</strong>
        </div>
      ) : null}

      {error ? <WorkbenchError message={error} onDismiss={() => setError(null)} /> : null}

      {preview ? (
        <>
          <div className="mb-3 flex items-center justify-between gap-2">
            <JsonDownloadBtn
              filename={`${preview.proposed_document.meta.id || "discovery"}.discovery.json`}
              data={preview}
              label="Export JSON"
              className="p2a-btn-card"
            />
          </div>
          <DiscoveryResultsPanel
            preview={preview}
            target={target}
            region={region}
            mergeActive={mergeActive}
            customTitle={customTitle}
            onCustomTitleChange={setCustomTitle}
            activeDocument={document}
            onPreviewOnCanvas={onPreviewOnCanvas}
            onApprove={() => void handleApprove()}
            busy={busy}
            resultTab={resultTab}
            onResultTabChange={setResultTab}
            resFilter={resFilter}
            onResFilterChange={setResFilter}
            statusFilter={statusFilter}
            onStatusFilterChange={setStatusFilter}
          />
        </>
      ) : (
        <div className="p2a-card rounded-xl border border-dashed p-6 text-center" data-testid="discovery-empty-state">
          <div className="mx-auto mb-2.5 flex h-11 w-11 items-center justify-center rounded-full border p2a-bdr p2a-bg-s">
            <IcoCloud className="h-5 w-5 p2a-aws" />
          </div>
          <h4 className="text-sm font-bold p2a-txt">Quick Start: Scan Infrastructure Safely</h4>
          <p className="mx-auto mt-1 max-w-xl p2a-xs p2a-muted">
            1. Pick a target (<strong>mock</strong> offline sample, <strong>ministack-live</strong> live local endpoint, or <strong>aws-live</strong> read-only AWS with profile/SSO).
            2. Choose region and optional service chips. 3. Inspect the inventory &amp; Canvas preview before naming and approving.
          </p>
          <div className="mt-3.5 flex flex-wrap items-center justify-center gap-2">
            <span className="p2a-xs p2a-muted">Read-only · saving requires explicit approval</span>
          </div>
        </div>
      )}
    </div>
  );
};

export default DiscoveryWorkbenchView;

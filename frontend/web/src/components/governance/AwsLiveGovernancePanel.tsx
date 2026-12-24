import React, { useEffect, useRef, useState } from "react";

import type { GovernanceApiPort } from "../../api/client";
import type {
  ArchitectureReviewBundle,
  AwsWorkloadSummary,
  LiveGovernanceReviewBundle,
  LiveGovernanceSource
} from "../../api/types";
import { isOfficialAwsDocUrl } from "./findingPresentation";
import { DismissibleBanner } from "../shell/DismissibleBanner";

const SOURCES: Array<{ id: LiveGovernanceSource; label: string }> = [
  { id: "securityhub", label: "Security Hub" },
  { id: "config", label: "AWS Config" },
  { id: "wa_tool", label: "Well-Architected Tool" }
];

export interface AwsLiveGovernancePanelProps {
  api: GovernanceApiPort;
  docId: string;
  pageId?: string;
  budget?: string;
  strict?: boolean;
  cachedLiveResult?: LiveGovernanceReviewBundle | null;
  getDiscoveryTargets?: () => Promise<{ aws_profiles?: string[] }>;
  onReconciledReview: (bundle: ArchitectureReviewBundle, liveResult: LiveGovernanceReviewBundle) => void;
}

export const AwsLiveGovernancePanel: React.FC<AwsLiveGovernancePanelProps> = ({
  api,
  docId,
  pageId,
  budget,
  strict,
  cachedLiveResult,
  getDiscoveryTargets,
  onReconciledReview
}) => {
  const [expanded, setExpanded] = useState(Boolean(cachedLiveResult));
  const [region, setRegion] = useState("us-east-1");
  const [profile, setProfile] = useState("");
  const [profiles, setProfiles] = useState<string[]>([]);
  const loadedProfiles = useRef(false);
  const [sources, setSources] = useState<LiveGovernanceSource[]>(SOURCES.map((source) => source.id));
  const [workloads, setWorkloads] = useState<AwsWorkloadSummary[]>([]);
  const [workloadId, setWorkloadId] = useState("");
  const [lens, setLens] = useState("");
  const [loadingWorkloads, setLoadingWorkloads] = useState(false);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<LiveGovernanceReviewBundle | null>(cachedLiveResult ?? null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setResult(cachedLiveResult ?? null);
    setExpanded(Boolean(cachedLiveResult));
    setError(null);
  }, [docId, cachedLiveResult]);

  useEffect(() => {
    if (!expanded || loadedProfiles.current || !getDiscoveryTargets) return;
    loadedProfiles.current = true;
    void getDiscoveryTargets().then((r) => setProfiles(r.aws_profiles ?? [])).catch(() => undefined);
  }, [expanded, getDiscoveryTargets]);

  const toggleSource = (source: LiveGovernanceSource) =>
    setSources((cur) => (cur.includes(source) ? cur.filter((i) => i !== source) : [...cur, source]));

  const loadWorkloads = async () => {
    if (!api.listAwsWorkloads) return;
    setLoadingWorkloads(true);
    setError(null);
    try {
      setWorkloads(await api.listAwsWorkloads({ region, profile: profile || undefined }));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Unable to load AWS workloads");
    } finally {
      setLoadingWorkloads(false);
    }
  };

  const runReview = async () => {
    if (!api.reviewAwsLive) return;
    setRunning(true);
    setError(null);
    try {
      const trimmed = budget?.trim() ?? "";
      const parsed = trimmed ? Number(trimmed) : undefined;
      const validBudget = parsed !== undefined && Number.isFinite(parsed) && parsed >= 0 ? parsed : undefined;
      const response = await api.reviewAwsLive(docId, {
        region,
        profile: profile || undefined,
        sources,
        wa_workload_id: workloadId || undefined,
        wa_lens: lens || undefined,
        max_findings: 500,
        strict: Boolean(strict),
        ...(validBudget !== undefined ? { budget: validBudget } : {}),
        ...(pageId ? { page_id: pageId } : {})
      });
      setResult(response.bundle);
      onReconciledReview(
        { ...response.bundle.offline, review: response.bundle.reconciled_review },
        response.bundle
      );
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Live AWS review failed");
    } finally {
      setRunning(false);
    }
  };

  if (!api.reviewAwsLive) return null;

  const wa = result?.live.wa_summary;
  const unmapped = result?.unmapped_findings ?? [];
  const pill = result
    ? `${result.reconciled_review.summary.open_count} open · ${unmapped.length} unmapped`
    : "Not scanned";

  return (
    <section className="p2a-card rounded border p-2" data-testid="aws-live-governance-panel">
      <button
        type="button"
        data-testid="aws-live-toggle-btn"
        onClick={() => setExpanded((v) => !v)}
        className="flex w-full items-center justify-between gap-2 text-left text-sm"
      >
        <span className="flex min-w-0 flex-wrap items-center gap-2">
          <span className="font-semibold">Live AWS governance</span>
          <span className="p2a-chip border p2a-bdr px-2 p2a-xs p2a-muted">{pill}</span>
        </span>
        <span className="p2a-btn-card h-7 shrink-0 px-2 text-xs">{expanded ? "Hide" : "Configure"}</span>
      </button>
      {expanded ? (
        <>
          <p className="mt-1 p2a-xs p2a-muted">
            Read-only evidence from deployed AWS resources; unmapped findings remain visible.
          </p>
          <div className="mt-2 flex justify-end">
            <button type="button" data-testid="aws-live-load-workloads" className="p2a-btn-card h-7 text-xs" onClick={() => void loadWorkloads()} disabled={loadingWorkloads || !api.listAwsWorkloads}>
              {loadingWorkloads ? "Loading..." : "Load WA workloads"}
            </button>
          </div>
          <div className="mt-2 grid gap-2 sm:grid-cols-4">
            <label className="text-xs p2a-sub">Region<input className="p2a-ctl mt-1 w-full" value={region} onChange={(e) => setRegion(e.target.value)} /></label>
            <label className="text-xs p2a-sub">Profile<input list="aws-live-profile-list" className="p2a-ctl mt-1 w-full" value={profile} onChange={(e) => setProfile(e.target.value)} placeholder="default" /><datalist id="aws-live-profile-list">{profiles.map((p) => <option key={p} value={p} />)}</datalist></label>
            <label className="text-xs p2a-sub">WA workload<select className="p2a-ctl mt-1 w-full" value={workloadId} onChange={(e) => setWorkloadId(e.target.value)}><option value="">Not selected</option>{workloads.map((w) => <option key={w.workload_id} value={w.workload_id}>{w.workload_name}</option>)}</select></label>
            <label className="text-xs p2a-sub">WA lens<input className="p2a-ctl mt-1 w-full" value={lens} onChange={(e) => setLens(e.target.value)} placeholder="optional alias" /></label>
          </div>
          <div className="mt-2 flex flex-wrap gap-2 text-xs">
            {SOURCES.map((s) => <label key={s.id} className="flex items-center gap-1 p2a-sub"><input type="checkbox" checked={sources.includes(s.id)} onChange={() => toggleSource(s.id)} />{s.label}</label>)}
            <button type="button" data-testid="aws-live-run-review" className="p2a-btn-navy h-7 px-3 text-xs" onClick={() => void runReview()} disabled={running || sources.length === 0}>{running ? "Scanning..." : "Run live review"}</button>
          </div>
          {error ? <DismissibleBanner tone="danger" className="mt-2 p-2" onDismiss={() => setError(null)}>{error}</DismissibleBanner> : null}
          {result ? (
            <>
              <div className="mt-3 grid gap-2 sm:grid-cols-3">
                {Object.values(result.live.source_reports).map((report) => (
                  <div key={report.source} data-testid={`aws-live-source-${report.source}`} className="p2a-card rounded border p-2 text-xs">
                    <div className="font-semibold">{report.source}</div>
                    <div className="p2a-muted">{report.status}</div>
                    {report.error ? <div className="p2a-twarn">{report.error}</div> : null}
                  </div>
                ))}
              </div>
              {wa ? (
                <div data-testid="aws-live-wa-summary" className="p2a-card mt-2 rounded border p-2 text-xs">
                  <div className="font-semibold">Well-Architected Tool: {wa.lens_alias} ({wa.workload_id})</div>
                  <div className="p2a-muted">High {wa.high_risk_count} · Medium {wa.medium_risk_count} · None {wa.none_risk_count} · Unanswered {wa.unanswered_count}</div>
                  {wa.improvements.length ? (
                    <ul className="mt-1 space-y-1">
                      {wa.improvements.map((item) => (
                        <li key={item.question_id}>
                          <span className="font-medium">{item.question_title || item.question_id}</span>{" "}
                          <span className="p2a-muted">· {item.pillar_id} · {item.risk}</span>
                          {isOfficialAwsDocUrl(item.improvement_plan_url) ? (
                            <a href={item.improvement_plan_url.trim()} target="_blank" rel="noopener noreferrer" className="p2a-tinf ml-1 font-semibold hover:underline">Plan ↗</a>
                          ) : null}
                        </li>
                      ))}
                    </ul>
                  ) : null}
                </div>
              ) : null}
              {unmapped.length > 0 ? (
                <div data-testid="aws-live-unmapped-list" className="p2a-card mt-2 rounded border p-2 text-xs">
                  <div className="font-semibold">Unmapped AWS findings ({unmapped.length})</div>
                  <ul className="mt-1 space-y-1">
                    {unmapped.map((item) => (
                      <li key={item.finding_id}>
                        <div className="font-medium">{item.title}</div>
                        <div className="p2a-muted">{item.severity} · {item.status} · {item.source}{item.resource_id ? ` · ${item.resource_id}` : ""}{(item.control_id || item.config_rule_id) ? ` · ${item.control_id || item.config_rule_id}` : ""}</div>
                        {item.description ? <div className="p2a-sub">{item.description}</div> : null}
                        {isOfficialAwsDocUrl(item.remediation_url) ? (
                          <a href={item.remediation_url.trim()} target="_blank" rel="noopener noreferrer" className="p2a-tinf font-semibold hover:underline">Remediation ↗</a>
                        ) : null}
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </>
          ) : null}
        </>
      ) : null}
    </section>
  );
};

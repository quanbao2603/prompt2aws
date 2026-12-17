import React, { useEffect, useState } from "react";

import type { GovernanceApiPort } from "../../api/client";
import type {
  ArchitectureReviewBundle,
  AwsWorkloadSummary,
  LiveGovernanceReviewBundle,
  LiveGovernanceSource
} from "../../api/types";

const SOURCES: Array<{ id: LiveGovernanceSource; label: string }> = [
  { id: "securityhub", label: "Security Hub" },
  { id: "config", label: "AWS Config" },
  { id: "wa_tool", label: "Well-Architected Tool" }
];

export interface AwsLiveGovernancePanelProps {
  api: GovernanceApiPort;
  docId: string;
  onReconciledReview: (bundle: ArchitectureReviewBundle) => void;
}

export const AwsLiveGovernancePanel: React.FC<AwsLiveGovernancePanelProps> = ({
  api,
  docId,
  onReconciledReview
}) => {
  const [region, setRegion] = useState("us-east-1");
  const [profile, setProfile] = useState("");
  const [sources, setSources] = useState<LiveGovernanceSource[]>(SOURCES.map((source) => source.id));
  const [workloads, setWorkloads] = useState<AwsWorkloadSummary[]>([]);
  const [workloadId, setWorkloadId] = useState("");
  const [lens, setLens] = useState("");
  const [loadingWorkloads, setLoadingWorkloads] = useState(false);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<LiveGovernanceReviewBundle | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setResult(null);
    setError(null);
  }, [docId]);

  const toggleSource = (source: LiveGovernanceSource) => {
    setSources((current) =>
      current.includes(source) ? current.filter((item) => item !== source) : [...current, source]
    );
  };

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
      const response = await api.reviewAwsLive(docId, {
        region,
        profile: profile || undefined,
        sources,
        wa_workload_id: workloadId || undefined,
        wa_lens: lens || undefined,
        max_findings: 500
      });
      setResult(response.bundle);
      onReconciledReview({
        ...response.bundle.offline,
        review: response.bundle.reconciled_review
      });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Live AWS review failed");
    } finally {
      setRunning(false);
    }
  };

  if (!api.reviewAwsLive) return null;

  return (
    <section className="p2a-card rounded border p-3" data-testid="aws-live-governance-panel">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold">Live AWS governance</h3>
          <p className="p2a-xs p2a-muted">Read-only evidence from deployed AWS resources; unmapped findings remain visible.</p>
        </div>
        <button type="button" data-testid="aws-live-load-workloads" className="p2a-btn-card h-7 text-xs" onClick={() => void loadWorkloads()} disabled={loadingWorkloads || !api.listAwsWorkloads}>
          {loadingWorkloads ? "Loading..." : "Load WA workloads"}
        </button>
      </div>
      <div className="mt-2 grid gap-2 sm:grid-cols-4">
        <label className="text-xs p2a-sub">Region<input className="p2a-ctl mt-1 w-full" value={region} onChange={(event) => setRegion(event.target.value)} /></label>
        <label className="text-xs p2a-sub">Profile<input className="p2a-ctl mt-1 w-full" value={profile} onChange={(event) => setProfile(event.target.value)} placeholder="default" /></label>
        <label className="text-xs p2a-sub">WA workload<select className="p2a-ctl mt-1 w-full" value={workloadId} onChange={(event) => setWorkloadId(event.target.value)}><option value="">Not selected</option>{workloads.map((workload) => <option key={workload.workload_id} value={workload.workload_id}>{workload.workload_name}</option>)}</select></label>
        <label className="text-xs p2a-sub">WA lens<input className="p2a-ctl mt-1 w-full" value={lens} onChange={(event) => setLens(event.target.value)} placeholder="optional alias" /></label>
      </div>
      <div className="mt-2 flex flex-wrap gap-2 text-xs">
        {SOURCES.map((source) => <label key={source.id} className="flex items-center gap-1 p2a-sub"><input type="checkbox" checked={sources.includes(source.id)} onChange={() => toggleSource(source.id)} />{source.label}</label>)}
        <button type="button" data-testid="aws-live-run-review" className="p2a-btn-navy h-7 px-3 text-xs" onClick={() => void runReview()} disabled={running || sources.length === 0}>{running ? "Scanning..." : "Run live review"}</button>
      </div>
      {error ? <div role="alert" className="p2a-badge-danger mt-2 rounded border p-2 text-xs">{error}</div> : null}
      {result ? <div className="mt-3 grid gap-2 sm:grid-cols-3">{Object.values(result.live.source_reports).map((report) => <div key={report.source} data-testid={`aws-live-source-${report.source}`} className="p2a-card rounded border p-2 text-xs"><div className="font-semibold">{report.source}</div><div className="p2a-muted">{report.status}</div>{report.error ? <div className="p2a-twarn">{report.error}</div> : null}</div>)}<div className="p2a-card rounded border p-2 text-xs"><div className="font-semibold">Unmapped findings</div><div className="p2a-muted">{result.unmapped_findings.length}</div></div></div> : null}
    </section>
  );
};

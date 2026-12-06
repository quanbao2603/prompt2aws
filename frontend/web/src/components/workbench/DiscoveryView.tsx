import React, { useEffect, useState } from "react";
import { AlertTriangle, Radar, ShieldCheck } from "lucide-react";

import type { WorkbenchApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  DiscoveryPreviewResponse,
  DiscoveryTargetInfo,
  DiscoveryTargetName,
  DiscoveryTargetsResponse
} from "../../api/types";
import { WorkbenchError } from "./WorkbenchShared";

export interface DiscoveryViewProps {
  api: WorkbenchApiPort;
  activeDocId: string;
  onApproveDiscoveredDoc: (doc: ArchitectureDocument) => Promise<void>;
}

const mkTarget = (target: string, kind: string, available = true, unavailable_reason?: string): DiscoveryTargetInfo =>
  ({ target, kind, available, supports_local: kind !== "aws_live", capabilities: {}, unavailable_reason });

const DEFAULT_TARGETS: DiscoveryTargetInfo[] = [
  ...["mock", "ministack", "ministack-live"].map((t) =>
    mkTarget(t, t === "mock" ? "mock" : "ministack")
  ),
  mkTarget("aws-live", "aws_live", false, "Metadata unavailable")
];

const formatTargetLabel = (t: DiscoveryTargetInfo) =>
  !t.available
    ? `${t.target} (Unavailable: ${t.unavailable_reason ?? "not configured"})`
    : t.target === "aws-live"
      ? "aws-live (Read-Only AWS)"
      : t.target === "mock"
        ? "mock (Offline)"
        : `${t.target} (Local)`;

const formatFailure = (item: { service?: string; message?: string } | string) =>
  typeof item === "string" ? item : item.service && item.message ? `${item.service}: ${item.message}` : item.service ?? item.message ?? "Failure";

export const DiscoveryWorkbenchView: React.FC<DiscoveryViewProps> = ({
  api,
  activeDocId,
  onApproveDiscoveredDoc
}) => {
  const [targetsInfo, setTargetsInfo] = useState<DiscoveryTargetsResponse | null>(null);
  const [targetsError, setTargetsError] = useState<string | null>(null);
  const [target, setTarget] = useState<DiscoveryTargetName>("mock");
  const [profile, setProfile] = useState("");
  const [ministackEndpoint, setMinistackEndpoint] = useState("");
  const [requestedServices, setRequestedServices] = useState("");
  const [region, setRegion] = useState("us-east-1");
  const [mergeActive, setMergeActive] = useState(false);
  const [preview, setPreview] = useState<DiscoveryPreviewResponse | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (typeof api.getDiscoveryTargets !== "function") return undefined;
    let active = true;
    void api
      .getDiscoveryTargets()
      .then((res) => {
        if (!active) return;
        setTargetsInfo(res);
        setTargetsError(null);
        if (res.aws_profiles?.length) setProfile((p) => (p && res.aws_profiles.includes(p) ? p : res.aws_profiles[0]));
      })
      .catch((err: unknown) => active && setTargetsError(err instanceof Error ? err.message : String(err)));
    return () => { active = false; };
  }, [api]);

  const targets = targetsInfo?.targets?.length ? targetsInfo.targets : DEFAULT_TARGETS;
  const selectedTargetInfo = targets.find((t) => t.target === target);
  const awsTargetInfo = targets.find((t) => t.target === "aws-live");
  const awsProfiles = targetsInfo?.aws_profiles ?? [];

  const handleRun = async () => {
    setBusy(true);
    setError(null);
    try {
      const services = requestedServices.split(",").map((s) => s.trim()).filter(Boolean);
      setPreview(
        await api.runDiscoveryPreview({
          target,
          region: region.trim() || "us-east-1",
          profile: target === "aws-live" && profile ? profile : undefined,
          ministackEndpoint: (target === "ministack" || target === "ministack-live") && ministackEndpoint.trim() ? ministackEndpoint.trim() : undefined,
          requestedServices: services.length ? services : undefined,
          mergeIntoDocumentId: mergeActive && activeDocId ? activeDocId : undefined
        })
      );
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const scanId = preview?.scan_id ?? preview?.provenance?.scan_id ?? "—";
  const truncatedAtLimit = Boolean(preview?.truncated_at_limit ?? preview?.provenance?.truncated_at_limit);
  const capCount = Object.keys(preview?.capabilities_snapshot ?? preview?.provenance?.capabilities_snapshot ?? {}).length;
  const previewPage = preview?.proposed_document.pages[0];

  const lbl = "mb-1 block font-semibold text-[var(--p2a-text-secondary)]";
  const inp = "p2a-input rounded border px-2.5 py-1.5 font-mono";

  return (
    <div className="flex h-full flex-col overflow-y-auto bg-[var(--p2a-surface-subtle)] p-5 text-[var(--p2a-text)]">
      <div className="p2a-card mb-4 space-y-3 rounded-xl border p-4 text-xs shadow-xs">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div className="flex flex-wrap items-end gap-3">
            <div>
              <label className={lbl}>Discovery Target</label>
              <select
                aria-label="Discovery Target"
                data-testid="discovery-target-select"
                value={target}
                onChange={(e) => setTarget(e.target.value as DiscoveryTargetName)}
                className="p2a-input rounded border px-2.5 py-1.5"
              >
                {targets.map((t) => (
                  <option key={t.target} value={t.target} disabled={!t.available} className="p2a-option">
                    {formatTargetLabel(t)}
                  </option>
                ))}
              </select>
            </div>
            {target === "aws-live" ? (
              <div>
                <label className={lbl}>AWS Profile</label>
                <select
                  aria-label="AWS Profile"
                  data-testid="discovery-profile-select"
                  value={profile}
                  onChange={(e) => setProfile(e.target.value)}
                  className={`${inp} w-32`}
                >
                  {awsProfiles.length > 0 ? (
                    awsProfiles.map((p) => (
                      <option key={p} value={p} className="p2a-option">{p}</option>
                    ))
                  ) : (
                    <option value="" className="p2a-option">(No profiles — env/default)</option>
                  )}
                </select>
              </div>
            ) : null}
            {target === "ministack" || target === "ministack-live" ? (
              <div>
                <label className={lbl}>MiniStack Endpoint</label>
                <input
                  type="text"
                  aria-label="MiniStack Endpoint"
                  data-testid="discovery-ministack-endpoint"
                  value={ministackEndpoint}
                  onChange={(e) => setMinistackEndpoint(e.target.value)}
                  placeholder="http://127.0.0.1:4566"
                  className={`${inp} w-32`}
                />
              </div>
            ) : null}
            <div>
              <label className={lbl}>AWS Region</label>
              <input type="text" aria-label="AWS Region" value={region} onChange={(e) => setRegion(e.target.value)} className={`${inp} w-32`} />
            </div>
            <div>
              <label className={lbl}>Services Filter</label>
              <input
                type="text"
                aria-label="Services Filter"
                value={requestedServices}
                onChange={(e) => setRequestedServices(e.target.value)}
                placeholder="ec2,s3,rds"
                className={`${inp} w-36`}
              />
            </div>
            {activeDocId ? (
              <label className="flex items-center gap-1.5 pb-1.5 text-[var(--p2a-text-secondary)]">
                <input type="checkbox" checked={mergeActive} onChange={(e) => setMergeActive(e.target.checked)} />
                Merge into active doc
              </label>
            ) : null}
          </div>
          <button
            type="button"
            data-testid="discovery-run-btn"
            disabled={busy || Boolean(selectedTargetInfo && !selectedTargetInfo.available)}
            onClick={() => void handleRun()}
            className="inline-flex items-center gap-1.5 rounded-lg bg-[#232F3E] px-4 py-2 font-semibold text-white disabled:opacity-40"
          >
            <Radar className="h-3.5 w-3.5 text-[#FF9900]" />
            {busy ? "Scanning..." : "Run Read-Only Discovery Preview"}
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-2 text-[11px]">
          {target === "aws-live" ? (
            <>
              <span data-testid="aws-readonly-badge" className="p2a-badge-success inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-semibold">
                <ShieldCheck className="h-3 w-3" /> Read-Only ($0)
              </span>
              <span data-testid="discovery-credential-status" className="text-[var(--p2a-text-muted)]">
                {targetsInfo?.credential_source ?? "unknown"} · {targetsInfo?.redacted_status ?? "unknown"}
              </span>
            </>
          ) : null}
          {awsTargetInfo && !awsTargetInfo.available && awsTargetInfo.unavailable_reason ? (
            <span data-testid="discovery-unavailable-reason" className="text-amber-500">
              aws-live: {awsTargetInfo.unavailable_reason}
            </span>
          ) : null}
          {targetsError ? <span className="text-amber-500">{targetsError}</span> : null}
        </div>
      </div>

      {error ? <WorkbenchError message={error} /> : null}

      {preview ? (
        <div className="p2a-card space-y-3 rounded-xl border p-4 text-xs shadow-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-sm font-bold">Discovery Preview: {preview.proposed_document.meta.title}</h3>
              <p data-testid="discovery-provenance" className="text-[var(--p2a-text-muted)]">
                scan_id: <strong data-testid="discovery-scan-id">{scanId}</strong> · {preview.provenance.target_kind ?? target} · {preview.provenance.region ?? region} · requires_approval: <strong>{String(preview.requires_approval)}</strong> · caps: {capCount} · truncated: <strong>{String(truncatedAtLimit)}</strong>
              </p>
            </div>
            <button
              type="button"
              data-testid="discovery-approve-btn"
              disabled={busy || preview.requires_approval !== true}
              onClick={() => void onApproveDiscoveredDoc(preview.proposed_document)}
              className="rounded-lg bg-emerald-600 px-4 py-2 font-semibold text-white disabled:opacity-40"
            >
              Approve &amp; Save to Workspace
            </button>
          </div>
          {truncatedAtLimit ? (
            <div data-testid="discovery-truncated-badge" className="p2a-btn-accent flex items-center gap-1.5 rounded border px-2.5 py-1 text-[11px]">
              <AlertTriangle className="h-3.5 w-3.5 text-amber-500" />
              Scan truncated (`truncated_at_limit: true`).
            </div>
          ) : null}
          {preview.partial_failures.length > 0 ? (
            <div data-testid="discovery-partial-failures" className="p2a-badge-danger rounded border p-2 text-[11px]">
              <strong>Partial failures ({preview.partial_failures.length})</strong>
              <ul className="mt-1 list-disc pl-4">
                {preview.partial_failures.map((item, idx) => <li key={idx}>{formatFailure(item)}</li>)}
              </ul>
            </div>
          ) : null}
          {preview.unknown_resource_ids.length > 0 ? (
            <div data-testid="discovery-unknown-resources" className="p2a-btn-accent rounded border p-2 text-[11px]">
              <strong>Unknown ({preview.unknown_resource_ids.length}):</strong>{" "}
              <span className="font-mono">{preview.unknown_resource_ids.join(", ")}</span>
            </div>
          ) : null}
          <pre className="max-h-60 overflow-auto rounded-lg bg-[var(--p2a-code-bg)] p-3 font-mono text-[11px] text-emerald-300">
            {JSON.stringify(
              {
                merge_summary: preview.merge_summary,
                containers: previewPage?.topology?.containers?.length ?? 0,
                nodes: previewPage?.topology?.nodes?.length ?? 0,
                edges: previewPage?.topology?.edges?.length ?? 0
              },
              null,
              2
            )}
          </pre>
        </div>
      ) : (
        <div className="p2a-card rounded-xl border border-dashed p-8 text-center text-xs text-[var(--p2a-text-muted)]">
          Discovery is strictly read-only and requires approval before saving.
        </div>
      )}
    </div>
  );
};

export default DiscoveryWorkbenchView;

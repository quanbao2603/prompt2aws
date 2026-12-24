import React, { useEffect, useMemo, useState } from "react";

import type { WorkbenchApiPort } from "../../../api/client";
import type {
  DiscoveryTargetInfo,
  DiscoveryTargetName,
  DiscoveryTargetsResponse,
  MinistackHealthResult
} from "../../../api/types";
import { DismissBtn } from "../../shell/DismissibleBanner";
import { IcoLoader, IcoSearch, IcoShield } from "../../SvgIcon";
import { DiscoveryInlineSsoPanel, type DiscoverySsoApi } from "./DiscoveryInlineSsoPanel";
import { errMsg, OptSel } from "../WorkbenchShared";

export const DISCOVERY_NEW_PAGE_SENTINEL = "__new_page__";

const COMMON_REGIONS =
  "us-east-1,us-east-2,us-west-1,us-west-2,ap-southeast-1,ap-southeast-2,ap-northeast-1,ap-south-1,eu-west-1,eu-central-1,eu-north-1,ca-central-1".split(",");

export interface DiscoveryControlsCardProps {
  api: DiscoverySsoApi & Pick<WorkbenchApiPort, "testMinistackConnection">;
  targets: DiscoveryTargetInfo[];
  targetsInfo: DiscoveryTargetsResponse | null;
  targetsError: string | null;
  onDismissTargetsError: () => void;
  target: DiscoveryTargetName;
  onTargetChange: (next: DiscoveryTargetName) => void;
  profile: string;
  onProfileChange: (next: string) => void;
  awsProfiles: string[];
  ministackEndpoint: string;
  onMinistackEndpointChange: (next: string) => void;
  region: string;
  onRegionChange: (next: string) => void;
  requestedServices: string;
  onRequestedServicesChange: (next: string) => void;
  activeServiceSet: Set<string>;
  discoverableServices: string[];
  onToggleService: (svc: string) => void;
  onClearServices: () => void;
  busy: boolean;
  selectedTargetInfo?: DiscoveryTargetInfo;
  awsTargetInfo?: DiscoveryTargetInfo;
  activeDocId: string;
  pages: ReadonlyArray<{ id: string; name?: string }>;
  mergeActive: boolean;
  onMergeActiveChange: (next: boolean) => void;
  mergePageId: string;
  onMergePageIdChange: (next: string) => void;
  awsSessionId: string;
  onAwsSessionIdChange: (sessionId: string, accountLabel?: string) => void;
  onOpenAwsImport?: () => void;
  onRun: () => void;
  onQuickMockRun: () => void;
}

export function formatDiscoveryTargetLabel(t: DiscoveryTargetInfo): string {
  if (!t.available) {
    return `${t.target} (Unavailable: ${t.unavailable_reason ?? "unconfigured"})`;
  }
  if (t.target === "aws-live") return "aws-live — Read-Only AWS";
  if (t.target === "mock") return "mock — Offline AWS Sample";
  if (t.target === "ministack") return "ministack — Offline MiniStack Sample (Static)";
  return "ministack-live — Live Local Endpoint";
}

export const DiscoveryControlsCard: React.FC<DiscoveryControlsCardProps> = ({
  api,
  targets,
  targetsInfo,
  targetsError,
  onDismissTargetsError,
  target,
  onTargetChange,
  profile,
  onProfileChange,
  awsProfiles,
  ministackEndpoint,
  onMinistackEndpointChange,
  region,
  onRegionChange,
  requestedServices,
  onRequestedServicesChange,
  activeServiceSet,
  discoverableServices,
  onToggleService,
  onClearServices,
  busy,
  selectedTargetInfo,
  awsTargetInfo,
  activeDocId,
  pages,
  mergeActive,
  onMergeActiveChange,
  mergePageId,
  onMergePageIdChange,
  awsSessionId,
  onAwsSessionIdChange,
  onOpenAwsImport,
  onRun,
  onQuickMockRun
}) => {
  const [msHealth, setMsHealth] = useState<MinistackHealthResult | null>(null);
  const [msProbing, setMsProbing] = useState(false);

  useEffect(() => {
    setMsHealth(null);
  }, [ministackEndpoint, target]);

  const targetDisabled = busy || Boolean(selectedTargetInfo && !selectedTargetInfo.available);
  const inp = "p2a-input w-full rounded-md border px-2 py-1.5 font-mono text-xs";
  const fld = (label: string, el: React.ReactNode) => (
    <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
      {label}
      {el}
    </label>
  );

  const mergePageOptions = useMemo(
    () => [
      ...pages.map((p) => [p.id, p.name || p.id] as const),
      [DISCOVERY_NEW_PAGE_SENTINEL, "+ New Page (Discovered)"] as const
    ],
    [pages]
  );

  const handleTestMiniStack = async () => {
    if (!api.testMinistackConnection) return;
    setMsProbing(true);
    try {
      setMsHealth(await api.testMinistackConnection(ministackEndpoint.trim() || "http://127.0.0.1:4566"));
    } catch (e) {
      setMsHealth({
        api_version: "v1",
        reachable: false,
        endpoint: ministackEndpoint,
        latency_ms: 0,
        message: errMsg(e)
      });
    } finally {
      setMsProbing(false);
    }
  };

  return (
    <div className="p2a-card mb-4 rounded-xl border p-4 text-xs" data-testid="discovery-controls-card">
      <div className="flex flex-wrap items-start justify-between gap-3 border-b p2a-bdr pb-3">
        <div>
          <h3 className="flex items-center gap-2 text-base font-bold p2a-txt">
            <IcoSearch className="h-4 w-4 p2a-aws" /> Cloud &amp; Local Architecture Discovery
          </h3>
          <p className="p2a-xs p2a-muted">
            Read-only infrastructure scan · builds a preview diagram before saving (never mutates cloud resources)
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            data-testid="discovery-quick-mock-btn"
            disabled={busy}
            onClick={onQuickMockRun}
            className="p2a-btn-card rounded-lg px-3 py-2 font-semibold"
          >
            Try Offline Mock Scan
          </button>
          <button
            type="button"
            data-testid="discovery-run-btn"
            disabled={targetDisabled}
            onClick={onRun}
            className="p2a-btn-amber inline-flex items-center gap-1.5 rounded-lg px-4 py-2 font-semibold"
          >
            {busy ? <IcoLoader className="h-3.5 w-3.5 animate-spin" /> : <IcoSearch className="h-3.5 w-3.5" />}
            {busy ? "Scanning..." : "Run Discovery Preview"}
          </button>
        </div>
      </div>

      <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
        {fld(
          "Discovery Target",
          <OptSel
            ariaLabel="Discovery Target"
            testId="discovery-target-select"
            value={target}
            onChange={(v) => onTargetChange(v as DiscoveryTargetName)}
            className={inp}
            options={targets.map((t) => [t.target, formatDiscoveryTargetLabel(t), !t.available] as const)}
          />
        )}
        {target === "aws-live"
          ? fld(
              "AWS Profile",
              <OptSel
                ariaLabel="AWS Profile"
                testId="discovery-profile-select"
                value={profile}
                onChange={onProfileChange}
                className={inp}
                options={awsProfiles.length ? awsProfiles : [["", "(No profiles)"]]}
              />
            )
          : target === "ministack" || target === "ministack-live"
            ? fld(
                "MiniStack Endpoint",
                <div className="flex gap-1.5">
                  <input
                    type="text"
                    aria-label="MiniStack Endpoint"
                    data-testid="discovery-ministack-endpoint"
                    value={ministackEndpoint}
                    onChange={(e) => onMinistackEndpointChange(e.target.value)}
                    placeholder="http://127.0.0.1:4566"
                    className={inp}
                  />
                  {target === "ministack-live" ? (
                    <button
                      type="button"
                      data-testid="discovery-test-ministack-btn"
                      disabled={msProbing}
                      onClick={() => void handleTestMiniStack()}
                      className="p2a-btn-card shrink-0 rounded-md px-2 py-1 font-semibold"
                    >
                      {msProbing ? "Testing..." : "Test"}
                    </button>
                  ) : null}
                </div>
              )
            : fld(
                "Source Mode",
                <div className="flex h-[30px] items-center rounded-md border p2a-bdr p2a-bg-s px-2 font-mono p2a-xs p2a-muted">
                  Offline sample · no credentials needed
                </div>
              )}
        {fld(
          "AWS Region",
          <>
            <input
              type="text"
              list="p2a-discovery-regions"
              aria-label="AWS Region"
              value={region}
              onChange={(e) => onRegionChange(e.target.value)}
              className={`${inp} w-full`}
            />
            <datalist id="p2a-discovery-regions">
              {COMMON_REGIONS.map((r) => (
                <option key={r} value={r} />
              ))}
            </datalist>
          </>
        )}
        {fld(
          "Services Filter",
          <input
            type="text"
            aria-label="Services Filter"
            value={requestedServices}
            onChange={(e) => onRequestedServicesChange(e.target.value)}
            placeholder="All supported (e.g. ec2,s3,rds)"
            className={inp}
          />
        )}
      </div>

      {target === "ministack" ? (
        <div className="mt-2 rounded-md border p2a-bdr p2a-bg-s px-2.5 py-1.5 p2a-xs p2a-muted">
          <strong>Static offline sample:</strong> choose <code>ministack-live</code> and enter your endpoint URL to probe or scan a live local MiniStack/LocalStack daemon.
        </div>
      ) : null}

      {target === "ministack-live" && msHealth ? (
        <div
          data-testid="discovery-ministack-health"
          className={`mt-2 inline-flex flex-wrap items-center gap-2 rounded-md border px-2.5 py-1 p2a-xs ${
            msHealth.reachable ? "p2a-badge-success" : "p2a-badge-danger"
          }`}
        >
          <span className="font-semibold">{msHealth.reachable ? "Reachable" : "Unreachable"}</span>
          <span className="font-mono">
            {msHealth.endpoint} · {msHealth.latency_ms} ms
          </span>
          <span>{msHealth.message}</span>
        </div>
      ) : null}

      {discoverableServices.length > 0 ? (
        <div className="mt-3 flex flex-wrap items-center gap-1.5" data-testid="discovery-svc-chips">
          <span className="p2a-xs font-semibold p2a-sub">Discoverable services ({discoverableServices.length}):</span>
          {discoverableServices.map((svc) => {
            const on = activeServiceSet.has(svc);
            return (
              <button
                key={svc}
                type="button"
                data-testid={`discovery-svc-chip-${svc}`}
                aria-pressed={on}
                onClick={() => onToggleService(svc)}
                className={`rounded-full border px-2 py-0.5 font-mono p2a-xs ${
                  on ? "p2a-btn-amber font-semibold" : "p2a-btn-card"
                }`}
              >
                {svc}
              </button>
            );
          })}
          {activeServiceSet.size > 0 ? (
            <button type="button" onClick={onClearServices} className="p2a-xs p2a-aws underline">
              Clear
            </button>
          ) : null}
        </div>
      ) : null}

      <div className="mt-3 flex flex-wrap items-center gap-2.5 border-t p2a-bdr pt-2.5 p2a-xs">
        {activeDocId ? (
          <>
            <label className="inline-flex cursor-pointer items-center gap-1.5 font-semibold p2a-sub">
              <input
                type="checkbox"
                data-testid="discovery-merge-checkbox"
                checked={mergeActive}
                onChange={(e) => onMergeActiveChange(e.target.checked)}
              />
              Merge into active canvas (preserves pinned layout)
            </label>
            {mergeActive && pages.length > 0 ? (
              <label className="inline-flex items-center gap-1 p2a-sub">
                Target Page:
                <select
                  aria-label="Merge Target Page"
                  data-testid="discovery-merge-page-select"
                  value={mergePageId}
                  onChange={(e) => onMergePageIdChange(e.target.value)}
                  className="p2a-ctl rounded border font-mono"
                >
                  {mergePageOptions.map(([id, name]) => (
                    <option key={id} value={id}>
                      {name}
                    </option>
                  ))}
                </select>
              </label>
            ) : null}
          </>
        ) : null}
        {target === "aws-live" ? (
          <>
            <span data-testid="aws-readonly-badge" className="p2a-badge-success inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-semibold">
              <IcoShield className="h-3 w-3" /> Read-Only ($0)
            </span>
            <span data-testid="discovery-credential-status" className="font-mono p2a-muted">
              {targetsInfo?.credential_source ?? "unknown"} · {targetsInfo?.redacted_status ?? "unknown"}
            </span>
            {targetsInfo?.aws_sso_available ? (
              <DiscoveryInlineSsoPanel
                api={api}
                awsSessionId={awsSessionId}
                onAwsSessionIdChange={onAwsSessionIdChange}
              />
            ) : null}
            {onOpenAwsImport ? (
              <button
                type="button"
                data-testid="discovery-open-cloud-login-btn"
                onClick={onOpenAwsImport}
                className="p2a-btn-card rounded px-2 py-0.5 font-semibold"
              >
                Open Cloud Login Modal
              </button>
            ) : null}
          </>
        ) : null}
        {awsTargetInfo && !awsTargetInfo.available && awsTargetInfo.unavailable_reason ? (
          <span data-testid="discovery-unavailable-reason" className="p2a-twarn">
            aws-live: {awsTargetInfo.unavailable_reason} — build server with <code>--features aws-live</code> to enable live AWS &amp; SSO.
          </span>
        ) : null}
        {targetsError ? (
          <span className="inline-flex items-center gap-1 p2a-twarn">
            {targetsError}
            <DismissBtn onClick={onDismissTargetsError} label="Dismiss targets error" sm />
          </span>
        ) : null}
      </div>
    </div>
  );
};

export default DiscoveryControlsCard;

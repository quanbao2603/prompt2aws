import React, { useEffect, useState } from "react";

import type { DiscoveryTargetsResponse, DriftCompareCloudRequest } from "../../../api/types";
import { IcoAlert } from "../../SvgIcon";
import { OptSel } from "../../workbench/WorkbenchShared";

const CLS_INPUT = "w-full rounded border p2a-bdr p2a-bg-s px-2 py-1.5 text-xs focus:outline-none";

export type CloudSourceTarget = "ministack" | "aws-live" | "mock";

export interface DriftCloudFormState {
  cloudTarget: CloudSourceTarget;
  region: string;
  profile: string;
  ministackEndpoint: string;
  accessKeyId: string;
  secretAccessKey: string;
  sessionToken: string;
}

export function defaultDriftCloudForm(): DriftCloudFormState {
  return {
    cloudTarget: "ministack",
    region: "us-east-1",
    profile: "",
    ministackEndpoint: "http://localhost:4566",
    accessKeyId: "",
    secretAccessKey: "",
    sessionToken: ""
  };
}

export function buildCloudCompareRequest(
  form: DriftCloudFormState,
  policy: string
): DriftCompareCloudRequest {
  const req: DriftCompareCloudRequest = {
    target: form.cloudTarget,
    region: form.region.trim() || "us-east-1",
    policy
  };
  if (form.cloudTarget === "ministack" && form.ministackEndpoint.trim()) {
    req.ministack_endpoint = form.ministackEndpoint.trim();
  }
  if (form.cloudTarget === "aws-live") {
    if (form.accessKeyId.trim() && form.secretAccessKey.trim()) {
      req.access_key_id = form.accessKeyId.trim();
      req.secret_access_key = form.secretAccessKey.trim();
      if (form.sessionToken.trim()) req.session_token = form.sessionToken.trim();
    } else if (form.profile.trim()) {
      req.profile = form.profile.trim();
    }
  }
  return req;
}

export interface DriftLiveCloudPanelProps {
  form: DriftCloudFormState;
  onFormChange: (next: DriftCloudFormState) => void;
  loadDiscoveryTargets?: () => Promise<DiscoveryTargetsResponse>;
}

export const DriftLiveCloudPanel: React.FC<DriftLiveCloudPanelProps> = ({
  form,
  onFormChange,
  loadDiscoveryTargets
}) => {
  const [showKeys, setShowKeys] = useState(false);
  const [targetsInfo, setTargetsInfo] = useState<DiscoveryTargetsResponse | null>(null);

  useEffect(() => {
    if (!loadDiscoveryTargets) return undefined;
    let active = true;
    void loadDiscoveryTargets().then(
      (res) => {
        if (!active) return;
        setTargetsInfo(res);
        if (res.aws_profiles.length > 0 && !form.profile) {
          onFormChange({ ...form, profile: res.aws_profiles[0] });
        }
      },
      () => {}
    );
    return () => { active = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loadDiscoveryTargets]);

  const profiles = targetsInfo?.aws_profiles ?? [];
  const patch = (partial: Partial<DriftCloudFormState>) => onFormChange({ ...form, ...partial });

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 text-xs">
      <div className="flex gap-1 rounded border p2a-bdr p-1">
        {([
          ["ministack", "MiniStack (Local)"],
          ["aws-live", "AWS Account"],
          ["mock", "Mock Sample"]
        ] as const).map(([id, label]) => (
          <button
            key={id}
            type="button"
            onClick={() => patch({ cloudTarget: id })}
            className={`flex-1 rounded px-2 py-1.5 font-medium ${
              form.cloudTarget === id ? "p2a-navy" : "p2a-sub"
            }`}
          >
            {label}
          </button>
        ))}
      </div>

      <div className="rounded border p2a-bdr p2a-bg-s p-2.5 p2a-sm p2a-sub">
        <div className="flex items-start gap-1.5">
          <IcoAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span>
            Read-only discovery comparison against your current diagram. Sync direction is locked to{" "}
            <strong className="p2a-txt">Cloud → Diagram</strong> (no cloud writeback).
          </span>
        </div>
      </div>

      {form.cloudTarget === "ministack" ? (
        <div className="flex flex-col gap-2.5">
          <label className="flex flex-col gap-1">
            <span className="font-semibold p2a-sub">MiniStack Endpoint</span>
            <input
              type="text"
              aria-label="MiniStack Endpoint"
              value={form.ministackEndpoint}
              onChange={(e) => patch({ ministackEndpoint: e.target.value })}
              placeholder="http://localhost:4566"
              className={CLS_INPUT}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="font-semibold p2a-sub">Region</span>
            <input
              type="text"
              aria-label="Cloud Region"
              value={form.region}
              onChange={(e) => patch({ region: e.target.value })}
              className={CLS_INPUT}
            />
          </label>
        </div>
      ) : null}

      {form.cloudTarget === "aws-live" ? (
        <div className="flex flex-col gap-2.5">
          <label className="flex flex-col gap-1">
            <span className="font-semibold p2a-sub">Region</span>
            <input
              type="text"
              aria-label="Cloud Region"
              value={form.region}
              onChange={(e) => patch({ region: e.target.value })}
              className={CLS_INPUT}
            />
          </label>
          {profiles.length > 0 ? (
            <label className="flex flex-col gap-1">
              <span className="font-semibold p2a-sub">AWS Profile</span>
              <OptSel
                ariaLabel="AWS Profile"
                value={form.profile}
                onChange={(profile) => patch({ profile })}
                options={profiles.map((p) => [p, p] as const)}
              />
            </label>
          ) : null}
          <button
            type="button"
            onClick={() => setShowKeys((v) => !v)}
            className="self-start p2a-sm font-medium p2a-tinf underline"
          >
            {showKeys ? "Hide temporary credentials" : "Enter temporary credentials manually"}
          </button>
          {showKeys ? (
            <div className="flex flex-col gap-2 rounded border p2a-bdr p-2">
              <input
                type="text"
                aria-label="Access Key ID"
                value={form.accessKeyId}
                onChange={(e) => patch({ accessKeyId: e.target.value })}
                placeholder="Access Key ID"
                className={CLS_INPUT}
              />
              <input
                type="password"
                aria-label="Secret Access Key"
                value={form.secretAccessKey}
                onChange={(e) => patch({ secretAccessKey: e.target.value })}
                placeholder="Secret Access Key"
                className={CLS_INPUT}
              />
              <input
                type="password"
                aria-label="Session Token"
                value={form.sessionToken}
                onChange={(e) => patch({ sessionToken: e.target.value })}
                placeholder="Session Token (optional)"
                className={CLS_INPUT}
              />
            </div>
          ) : null}
          {!showKeys && profiles.length === 0 ? (
            <p className="p2a-xs p2a-muted">
              No local AWS profiles detected. Configure ~/.aws or enter temporary credentials.
            </p>
          ) : null}
        </div>
      ) : null}

      {form.cloudTarget === "mock" ? (
        <p className="p2a-sm p2a-muted">
          Uses the built-in offline Mock AWS sample so you can test cloud drift comparison without credentials.
        </p>
      ) : null}
    </div>
  );
};

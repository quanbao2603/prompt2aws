import React, { useEffect, useRef, useState } from "react";

import type { WorkbenchApiPort } from "../../api/client";
import type {
  AwsSsoAccountDto,
  AwsSsoCredentialsGrantDto,
  AwsSsoDeviceAuthDto,
  AwsSsoRoleDto,
  DiscoveryPreviewResponse
} from "../../api/types";
import { ModalShell } from "./ModalShell";
import { IcoCheck, IcoCloudImport, IcoLoader } from "../SvgIcon";

type AwsTab = "ministack" | "aws";
type SsoStep = "idle" | "setup" | "polling" | "pick_account" | "authenticated";

const inp = "p2a-aws-inp";
const errText = (err: unknown): string =>
  err && typeof err === "object" && "message" in err && typeof (err as { message?: unknown }).message === "string"
    ? (err as { message: string }).message
    : err instanceof Error ? err.message : String(err ?? "Request failed");

const Field: React.FC<{
  id: string;
  label: React.ReactNode;
  value: string;
  onChange: (v: string) => void;
  testId?: string;
  placeholder?: string;
  type?: string;
  cls?: string;
  disabled?: boolean;
  autoComplete?: string;
}> = ({ id, label, value, onChange, testId, placeholder, type, cls, disabled, autoComplete }) => (
  <div>
    <label htmlFor={id} className="p2a-aws-lbl">{label}</label>
    <input
      id={id}
      data-testid={testId}
      type={type}
      autoComplete={autoComplete}
      disabled={disabled}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      className={`${inp}${cls ? ` ${cls}` : ""}`}
      placeholder={placeholder}
    />
  </div>
);

export interface AwsImportModalProps {
  open: boolean;
  api: WorkbenchApiPort;
  activeDocId: string;
  onPreviewDiscovery: (preview: DiscoveryPreviewResponse) => void;
  onNotice?: (msg: string) => void;
  onClose: () => void;
}

export const AwsImportModal: React.FC<AwsImportModalProps> = ({ open, api, activeDocId, onPreviewDiscovery, onNotice, onClose }) => {
  const [tab, setTab] = useState<AwsTab>("aws");
  const [awsLiveOk, setAwsLiveOk] = useState(true);
  const [awsSsoAvailable, setAwsSsoAvailable] = useState(true);
  const [awsProfiles, setAwsProfiles] = useState<string[]>([]);
  const [ms, setMs] = useState({ ep: "http://localhost:4566", region: "us-east-1", merge: false });
  const [aws, setAws] = useState({ region: "us-east-1", ak: "", sk: "", tok: "", profile: "" });
  const [sso, setSso] = useState<{
    step: SsoStep;
    startUrl: string;
    region: string;
    device: AwsSsoDeviceAuthDto | null;
    accounts: AwsSsoAccountDto[];
    accountId: string;
    roles: AwsSsoRoleDto[];
    roleName: string;
    grant: AwsSsoCredentialsGrantDto | null;
  }>({ step: "idle", startUrl: "", region: "us-east-1", device: null, accounts: [], accountId: "", roles: [], roleName: "", grant: null });
  const [busy, setBusy] = useState(false);
  const [ssoBusy, setSsoBusy] = useState(false);
  const [rolesBusy, setRolesBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const pollTimer = useRef<number | null>(null);
  const pollCancelled = useRef(false);

  const clearPollTimer = () => {
    if (pollTimer.current !== null) { window.clearTimeout(pollTimer.current); pollTimer.current = null; }
  };

  useEffect(() => {
    if (!open) return undefined;
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => { window.removeEventListener("keydown", onKey); pollCancelled.current = true; clearPollTimer(); };
  }, [open, onClose]);

  useEffect(() => {
    if (!open) return undefined;
    let active = true;
    setError(null); setNotice(null);
    void api.getDiscoveryTargets().then((res) => {
      if (!active) return;
      const info = (res.targets ?? []).find((t) => t.target === "aws-live");
      setAwsLiveOk(info ? info.available : true);
      setAwsSsoAvailable(Boolean(res.aws_sso_available));
      const profiles = res.aws_profiles ?? [];
      setAwsProfiles(profiles);
      if (profiles.length > 0) setAws((s) => ({ ...s, profile: profiles.includes(s.profile) ? s.profile : profiles[0] }));
    }).catch(() => undefined);
    return () => { active = false; };
  }, [api, open]);

  const activeSsoId = sso.grant?.aws_session_id ?? "";
  const hasManualKeys = Boolean(aws.ak.trim() && aws.sk.trim());
  const awsCanSubmit = !busy && awsLiveOk && Boolean(activeSsoId || hasManualKeys || (!aws.ak.trim() && !aws.sk.trim() && aws.profile));

  const finishPreview = (preview: DiscoveryPreviewResponse) => {
    const page = preview.proposed_document?.pages?.[0];
    const count = (page?.topology?.nodes?.length ?? 0) + (page?.topology?.containers?.length ?? 0);
    if (count > 0) {
      onPreviewDiscovery(preview);
      if (preview.partial_failures?.length && onNotice) onNotice(`Discovered ${count} resources (${preview.partial_failures.length} warnings).`);
      onClose();
      return;
    }
    setNotice("Scan connected, but 0 resources were found in this region.");
  };

  const handleDiscover = async (isMini: boolean) => {
    setBusy(true); setError(null); setNotice(null);
    try {
      const mergeIntoDocumentId = (isMini ? ms.merge : ms.merge) && activeDocId ? activeDocId : undefined;
      const preview = await api.runDiscoveryPreview({
        target: isMini ? "ministack-live" : "aws-live",
        ...(isMini ? { ministackEndpoint: ms.ep.trim() || "http://localhost:4566", region: ms.region.trim() || "us-east-1" }
          : {
              region: aws.region.trim() || "us-east-1",
              ...(activeSsoId ? { awsSessionId: activeSsoId } : hasManualKeys ? {
                accessKeyId: aws.ak.trim(), secretAccessKey: aws.sk.trim(),
                ...(aws.tok.trim() ? { sessionToken: aws.tok.trim() } : {})
              } : { profile: aws.profile })
            }),
        ...(mergeIntoDocumentId ? { mergeIntoDocumentId } : {})
      });
      if (!isMini) setAws((s) => ({ ...s, sk: "", tok: "" }));
      finishPreview(preview);
    } catch (err) { setError(errText(err)); } finally { setBusy(false); }
  };

  const loadRoles = async (deviceId: string, accountId: string) => {
    setRolesBusy(true); setError(null);
    try {
      const roles = await api.listAwsSsoRoles(deviceId, accountId);
      setSso((s) => ({ ...s, roles, roleName: roles[0]?.role_name ?? "" }));
      return roles;
    } catch (err) { setError(errText(err)); return []; } finally { setRolesBusy(false); }
  };

  const handleAssumeRole = async (deviceId: string, accountId: string, roleName: string) => {
    setSsoBusy(true); setError(null); setNotice(null);
    try {
      const grant = await api.assumeAwsSsoRole({ device_session_id: deviceId, account_id: accountId, role_name: roleName });
      setSso((s) => ({ ...s, grant, step: "authenticated" }));
      setAws((s) => ({ ...s, ak: "", sk: "", tok: "" }));
    } catch (err) { setError(errText(err)); } finally { setSsoBusy(false); }
  };

  const handleStartSso = async () => {
    if (!sso.startUrl.trim()) return setError("Enter your AWS SSO Start URL.");
    setSsoBusy(true); setError(null); setNotice(null); clearPollTimer(); pollCancelled.current = false;
    try {
      const dev = await api.startAwsSso({ start_url: sso.startUrl.trim(), sso_region: sso.region.trim() || "us-east-1" });
      setSso((s) => ({ ...s, device: dev, step: "polling" }));
      if (typeof window !== "undefined") window.open(dev.verification_uri_complete || dev.verification_uri, "_blank", "noopener,noreferrer");
      const pollOnce = (deviceId: string, delayMs: number) => {
        pollTimer.current = window.setTimeout(() => {
          if (pollCancelled.current) return;
          void api.pollAwsSso(deviceId).then(async (res) => {
            if (pollCancelled.current) return;
            if (res.outcome.status === "pending") {
              pollOnce(deviceId, Math.max(2000, res.outcome.interval_secs * 1000));
              return;
            }
            if (res.outcome.status === "expired") {
              setSso((s) => ({ ...s, step: "idle" })); setError("AWS SSO device code expired. Please start again."); return;
            }
            const accounts = res.outcome.accounts ?? [];
            if (accounts.length === 0) { setSso((s) => ({ ...s, step: "idle" })); setError("Authorized, but no AWS accounts found."); return; }
            const firstAcc = accounts[0].account_id;
            setSso((s) => ({ ...s, accounts, accountId: firstAcc, step: "pick_account" }));
            const roles = await loadRoles(deviceId, firstAcc);
            if (accounts.length === 1 && roles.length === 1) await handleAssumeRole(deviceId, firstAcc, roles[0].role_name);
          }).catch((err) => { if (!pollCancelled.current) { setSso((s) => ({ ...s, step: "idle" })); setError(errText(err)); } });
        }, delayMs);
      };
      pollOnce(dev.device_session_id, Math.max(2500, dev.interval_secs * 1000));
    } catch (err) { setError(errText(err)); } finally { setSsoBusy(false); }
  };

  const cancelSso = () => {
    pollCancelled.current = true; clearPollTimer();
    if (sso.device?.device_session_id) void api.clearAwsSsoSession(sso.device.device_session_id).catch(() => undefined);
    setSso((s) => ({ ...s, step: "idle", device: null, accounts: [], roles: [] }));
  };

  const signOutSso = () => {
    if (sso.grant?.aws_session_id) void api.clearAwsSsoSession(sso.grant.aws_session_id).catch(() => undefined);
    if (sso.device?.device_session_id) void api.clearAwsSsoSession(sso.device.device_session_id).catch(() => undefined);
    setSso((s) => ({ ...s, grant: null, device: null, step: "idle" }));
  };

  if (!open) return null;
  const accName = sso.accounts.find((a) => a.account_id === sso.grant?.account_id)?.account_name ?? sso.grant?.account_id ?? "";
  const chk = activeDocId ? (
    <label className="p2a-aws-chk"><input type="checkbox" checked={ms.merge} onChange={(e) => setMs((s) => ({ ...s, merge: e.target.checked }))} /><span>Merge into active canvas</span></label>
  ) : null;

  const ssoBody = !awsSsoAvailable ? (
    <p className="p2a-twarn text-[11px]">Requires server built with <code>--features aws-live</code>.</p>
  ) : sso.step === "idle" ? (
    <button type="button" data-testid="aws-sso-open-btn" onClick={() => setSso((s) => ({ ...s, startUrl: "", step: "setup" }))} className="p2a-sso-btn">Login with AWS SSO</button>
  ) : sso.step === "setup" ? (
    <div className="p2a-s2">
      <Field id="aws-sso-url" testId="aws-sso-start-url" label="SSO Start URL" value={sso.startUrl} onChange={(v) => setSso((s) => ({ ...s, startUrl: v }))} placeholder="https://d-xxxxxxxxxx.awsapps.com/start" cls="font-mono" />
      <Field id="aws-sso-reg" testId="aws-sso-region" label="SSO Region" value={sso.region} onChange={(v) => setSso((s) => ({ ...s, region: v }))} placeholder="us-east-1" cls="font-mono" />
      <div className="p2a-aws-row"><button type="button" data-testid="aws-sso-start-btn" disabled={ssoBusy} onClick={() => void handleStartSso()} className="p2a-sso-btn flex-1">{ssoBusy ? "Starting..." : "Continue"}</button><button type="button" onClick={() => setSso((s) => ({ ...s, step: "idle" }))} className="p2a-btn-card px-3">Cancel</button></div>
    </div>
  ) : sso.step === "polling" && sso.device ? (
    <div className="p2a-s2">
      <div className="flex items-center justify-between gap-2"><span className="p2a-aws-note">Code</span><span data-testid="aws-sso-user-code" className="p2a-code rounded px-2 py-0.5 font-mono text-sm font-bold tracking-wider text-slate-100">{sso.device.user_code}</span></div>
      <div className="p2a-aws-row"><a href={sso.device.verification_uri_complete || sso.device.verification_uri} target="_blank" rel="noopener noreferrer" className="p2a-sso-btn flex-1">Open AWS Login Page</a><button type="button" onClick={cancelSso} className="p2a-btn-card px-3">Cancel</button></div>
      <div className="p2a-aws-note flex items-center gap-1.5"><IcoLoader className="h-3.5 w-3.5 animate-spin" /><span>Waiting for AWS authorization...</span></div>
    </div>
  ) : sso.step === "pick_account" && sso.device ? (
    <div className="p2a-s2">
      <div className="p2a-aws-grid2">
        <div><label htmlFor="aws-sso-acc" className="p2a-aws-lbl">Account</label><select id="aws-sso-acc" data-testid="aws-sso-account-select" value={sso.accountId} onChange={(e) => { const n = e.target.value; const devId = sso.device ? sso.device.device_session_id : ""; setSso((s) => ({ ...s, accountId: n })); if (n && devId) void loadRoles(devId, n); }} className={inp}>{sso.accounts.map((a) => <option key={a.account_id} value={a.account_id}>{a.account_name} ({a.account_id})</option>)}</select></div>
        <div><label htmlFor="aws-sso-role" className="p2a-aws-lbl">Role</label><select id="aws-sso-role" data-testid="aws-sso-role-select" value={sso.roleName} onChange={(e) => setSso((s) => ({ ...s, roleName: e.target.value }))} className={inp}>{sso.roles.map((r) => <option key={r.role_name} value={r.role_name}>{r.role_name}</option>)}</select></div>
      </div>
      <div className="p2a-aws-row"><button type="button" data-testid="aws-sso-use-role-btn" disabled={ssoBusy || rolesBusy || !sso.accountId || !sso.roleName} onClick={() => { if (sso.device) void handleAssumeRole(sso.device.device_session_id, sso.accountId, sso.roleName); }} className="p2a-sso-btn flex-1">{ssoBusy ? "Assuming..." : "Use Role Credentials"}</button><button type="button" onClick={cancelSso} className="p2a-btn-card px-3">Cancel</button></div>
    </div>
  ) : sso.step === "authenticated" && sso.grant ? (
    <div className="p2a-s2">
      <div data-testid="aws-sso-status" className="p2a-badge-success flex items-center gap-1.5 rounded-md border px-2.5 py-1.5 text-[11px] font-semibold"><IcoCheck className="h-3.5 w-3.5 shrink-0" /><span className="truncate">Signed in via AWS SSO</span></div>
      <div className="p2a-aws-note font-mono">{accName} · {sso.grant.role_name} · {sso.grant.access_key_id_masked}</div>
      <button type="button" data-testid="aws-sso-signout-btn" onClick={signOutSso} className="p2a-btn-card w-full justify-center">Sign out</button>
    </div>
  ) : null;

  return (
    <ModalShell open={open} onClose={onClose} ariaLabel="Import from AWS" closeLabel="Close Import from AWS" testId="aws-import-modal" maxWidth="max-w-lg" icon={<IcoCloudImport className="h-4 w-4 shrink-0 p2a-aws" />} title="Import from AWS">
      <div className="p2a-aws-tabs" role="tablist" aria-label="Import source">
        {([["ministack", "MiniStack (Local)"], ["aws", "AWS Account"]] as const).map(([id, lbl]) => (
          <button key={id} type="button" role="tab" aria-selected={tab === id} data-testid={`aws-import-tab-${id}`} data-active={tab === id ? "true" : "false"} onClick={() => { setTab(id); setError(null); setNotice(null); }} className="p2a-aws-tab">{lbl}</button>
        ))}
      </div>
      <div className="p2a-s3 flex-1 overflow-y-auto p-4 text-xs">
        {error ? <div role="alert" className="p2a-aws-err">{error}</div> : null}
        {notice ? <div className="p2a-aws-ok">{notice}</div> : null}
        {tab === "ministack" ? (
          <div className="p2a-s3">
            <div className="p2a-aws-grid2">
              <Field id="aws-ms-ep" testId="aws-import-ministack-endpoint" label="Endpoint" value={ms.ep} onChange={(v) => setMs((s) => ({ ...s, ep: v }))} cls="p2a-aws-ch font-mono" placeholder="http://localhost:4566" />
              <Field id="aws-ms-rg" testId="aws-import-ministack-region" label="Region" value={ms.region} onChange={(v) => setMs((s) => ({ ...s, region: v }))} cls="p2a-aws-ch font-mono" placeholder="us-east-1" />
            </div>
            <p className="p2a-aws-note">Reads resources from local MiniStack / LocalStack on loopback port 4566.</p>
            {chk}
            <button type="button" data-testid="aws-import-discover-btn" disabled={busy} onClick={() => void handleDiscover(true)} className="p2a-aws-btn"><IcoCloudImport className="h-4 w-4" /><span>{busy ? "Scanning MiniStack..." : "Discover Resources"}</span></button>
          </div>
        ) : (
          <div className="p2a-s3">
            <div className="p2a-sso-box p2a-s2">
              <div><div className="p2a-aws text-xs font-semibold">Login with AWS SSO</div><p className="p2a-aws-note mt-0.5">Authenticate via AWS IAM Identity Center to auto-fill credentials.</p></div>
              {ssoBody}
            </div>
            <div className="p2a-aws-divider">or enter keys manually</div>
            <div className="p2a-s2">
              <Field id="aws-rg" testId="aws-import-region" label="Region" value={aws.region} onChange={(v) => setAws((s) => ({ ...s, region: v }))} placeholder="us-east-1" />
              <Field id="aws-ak" testId="aws-import-access-key" label="Access Key ID" value={aws.ak} onChange={(v) => setAws((s) => ({ ...s, ak: v }))} autoComplete="off" disabled={Boolean(activeSsoId)} placeholder="AKIAIOSFODNN7EXAMPLE" />
              <Field id="aws-sk" testId="aws-import-secret-key" label="Secret Access Key" type="password" value={aws.sk} onChange={(v) => setAws((s) => ({ ...s, sk: v }))} autoComplete="off" disabled={Boolean(activeSsoId)} placeholder="wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY" />
              <Field id="aws-st" testId="aws-import-session-token" label={<>Session Token <span className="font-normal p2a-muted">(optional, for SSO)</span></>} type="password" value={aws.tok} onChange={(v) => setAws((s) => ({ ...s, tok: v }))} autoComplete="off" disabled={Boolean(activeSsoId)} placeholder="Temporary session token" />
              {!activeSsoId && !hasManualKeys && awsProfiles.length > 0 ? <div><label htmlFor="aws-prof" className="p2a-aws-lbl">Local AWS Profile</label><select id="aws-prof" data-testid="aws-import-profile" value={aws.profile} onChange={(e) => setAws((s) => ({ ...s, profile: e.target.value }))} className={inp}>{awsProfiles.map((p) => <option key={p} value={p}>{p}</option>)}</select></div> : null}
              {!awsLiveOk ? <div className="p2a-aws-err">aws-live unavailable</div> : null}
              {chk}
              <button type="button" data-testid="aws-import-discover-btn" disabled={!awsCanSubmit} onClick={() => void handleDiscover(false)} className="p2a-aws-btn"><IcoCloudImport className="h-4 w-4" /><span>{busy ? "Discovering..." : "Discover Resources"}</span></button>
              <p className="p2a-aws-note text-center">Keys stay in RAM for this request only and are never saved to disk.</p>
            </div>
          </div>
        )}
      </div>
    </ModalShell>
  );
};

export default AwsImportModal;

import React, { useEffect, useRef, useState } from "react";

import type { WorkbenchApiPort } from "../../../api/client";
import type {
  AwsSsoAccountDto,
  AwsSsoCredentialsGrantDto,
  AwsSsoDeviceAuthDto,
  AwsSsoRoleDto
} from "../../../api/types";
import { IcoCheck, IcoLoader } from "../../SvgIcon";
import { errMsg } from "../WorkbenchShared";

export type DiscoverySsoApi = Pick<
  WorkbenchApiPort,
  "startAwsSso" | "pollAwsSso" | "listAwsSsoRoles" | "assumeAwsSsoRole" | "clearAwsSsoSession"
>;

export interface DiscoveryInlineSsoPanelProps {
  api: DiscoverySsoApi;
  awsSessionId: string;
  onAwsSessionIdChange: (sessionId: string, accountLabel?: string) => void;
}

export const DiscoveryInlineSsoPanel: React.FC<DiscoveryInlineSsoPanelProps> = ({
  api,
  awsSessionId,
  onAwsSessionIdChange
}) => {
  const [open, setOpen] = useState(false);
  const [startUrl, setStartUrl] = useState("");
  const [ssoRegion, setSsoRegion] = useState("us-east-1");
  const [device, setDevice] = useState<AwsSsoDeviceAuthDto | null>(null);
  const [accounts, setAccounts] = useState<AwsSsoAccountDto[]>([]);
  const [accountId, setAccountId] = useState("");
  const [roles, setRoles] = useState<AwsSsoRoleDto[]>([]);
  const [roleName, setRoleName] = useState("");
  const [grant, setGrant] = useState<AwsSsoCredentialsGrantDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const pollTimer = useRef<number | null>(null);
  const cancelled = useRef(false);

  useEffect(
    () => () => {
      cancelled.current = true;
      if (pollTimer.current !== null) window.clearTimeout(pollTimer.current);
    },
    []
  );

  const loadRoles = async (devId: string, accId: string) => {
    const list = await api.listAwsSsoRoles(devId, accId);
    setRoles(list);
    setRoleName(list[0]?.role_name ?? "");
    return list;
  };

  const handleStart = async () => {
    if (!startUrl.trim()) {
      setErr("Enter your AWS SSO Start URL.");
      return;
    }
    setBusy(true);
    setErr(null);
    cancelled.current = false;
    try {
      const dev = await api.startAwsSso({ start_url: startUrl.trim(), sso_region: ssoRegion.trim() || "us-east-1" });
      setDevice(dev);
      window.open(dev.verification_uri_complete || dev.verification_uri, "_blank", "noopener,noreferrer");
      const pollOnce = (devId: string, delay: number) => {
        pollTimer.current = window.setTimeout(() => {
          if (cancelled.current) return;
          void api.pollAwsSso(devId).then(async (res) => {
            if (cancelled.current) return;
            if (res.outcome.status === "pending") {
              pollOnce(devId, Math.max(2000, res.outcome.interval_secs * 1000));
              return;
            }
            if (res.outcome.status === "expired") {
              setDevice(null);
              setErr("AWS SSO device code expired.");
              return;
            }
            const accs = res.outcome.accounts ?? [];
            if (!accs.length) {
              setDevice(null);
              setErr("No AWS accounts found.");
              return;
            }
            const firstAcc = accs[0].account_id;
            setAccounts(accs);
            setAccountId(firstAcc);
            const rls = await loadRoles(devId, firstAcc);
            if (accs.length === 1 && rls.length === 1) {
              const g = await api.assumeAwsSsoRole({ device_session_id: devId, account_id: firstAcc, role_name: rls[0].role_name });
              setGrant(g);
              onAwsSessionIdChange(g.aws_session_id, `${accs[0].account_name} · ${g.role_name}`);
            }
          }).catch((e: unknown) => {
            if (!cancelled.current) {
              setDevice(null);
              setErr(errMsg(e));
            }
          });
        }, delay);
      };
      pollOnce(dev.device_session_id, Math.max(2500, dev.interval_secs * 1000));
    } catch (e) {
      setErr(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const handleAssume = async () => {
    if (!device || !accountId || !roleName) return;
    setBusy(true);
    setErr(null);
    try {
      const g = await api.assumeAwsSsoRole({ device_session_id: device.device_session_id, account_id: accountId, role_name: roleName });
      setGrant(g);
      const acc = accounts.find((a) => a.account_id === accountId)?.account_name ?? accountId;
      onAwsSessionIdChange(g.aws_session_id, `${acc} · ${g.role_name}`);
    } catch (e) {
      setErr(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSignOut = () => {
    cancelled.current = true;
    if (pollTimer.current !== null) window.clearTimeout(pollTimer.current);
    if (grant?.aws_session_id) void api.clearAwsSsoSession(grant.aws_session_id).catch(() => undefined);
    if (device?.device_session_id) void api.clearAwsSsoSession(device.device_session_id).catch(() => undefined);
    setGrant(null);
    setDevice(null);
    setAccounts([]);
    setRoles([]);
    onAwsSessionIdChange("");
  };

  return (
    <div className="mt-2 flex flex-wrap items-center gap-2">
      {grant ? (
        <>
          <span data-testid="discovery-sso-status" className="p2a-badge-success inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-semibold">
            <IcoCheck className="h-3 w-3" /> SSO Active ({grant.role_name} · {grant.access_key_id_masked})
          </span>
          <button type="button" data-testid="discovery-sso-signout-btn" onClick={handleSignOut} className="p2a-btn-card px-2 py-0.5">
            Sign out
          </button>
        </>
      ) : (
        <>
          <button
            type="button"
            data-testid="discovery-sso-toggle-btn"
            onClick={() => setOpen((v) => !v)}
            className="p2a-btn-amber rounded px-2.5 py-1 font-semibold"
          >
            {open ? "Hide AWS SSO Login" : "Login with AWS SSO (Read-Only)"}
          </button>
          {awsSessionId ? <span className="font-mono p2a-tok">SSO session ready</span> : null}
        </>
      )}
      {open && !grant ? (
        <div className="mt-1 flex w-full flex-wrap items-end gap-2 rounded-lg border p2a-bdr p2a-bg-s p-2">
          {!device ? (
            <>
              <label className="flex min-w-[180px] flex-1 flex-col gap-1 p2a-xs font-semibold p2a-sub">
                SSO Start URL
                <input
                  type="text"
                  data-testid="discovery-sso-start-url"
                  value={startUrl}
                  onChange={(e) => setStartUrl(e.target.value)}
                  placeholder="https://d-xxxxxxxxxx.awsapps.com/start"
                  className="p2a-input rounded border px-2 py-1 font-mono text-xs"
                />
              </label>
              <label className="flex w-28 flex-col gap-1 p2a-xs font-semibold p2a-sub">
                SSO Region
                <input
                  type="text"
                  data-testid="discovery-sso-region"
                  value={ssoRegion}
                  onChange={(e) => setSsoRegion(e.target.value)}
                  className="p2a-input rounded border px-2 py-1 font-mono text-xs"
                />
              </label>
              <button
                type="button"
                data-testid="discovery-sso-start-btn"
                disabled={busy}
                onClick={() => void handleStart()}
                className="p2a-btn-navy rounded px-3 py-1.5 font-semibold"
              >
                {busy ? "Starting..." : "Continue"}
              </button>
            </>
          ) : accounts.length === 0 ? (
            <div className="flex flex-wrap items-center gap-2">
              <span className="p2a-xs p2a-muted">Device code:</span>
              <span data-testid="discovery-sso-user-code" className="p2a-code rounded px-2 py-0.5 font-mono font-bold">
                {device.user_code}
              </span>
              <a href={device.verification_uri_complete || device.verification_uri} target="_blank" rel="noopener noreferrer" className="p2a-btn-card rounded px-2.5 py-1">
                Open AWS Login
              </a>
              <span className="inline-flex items-center gap-1 p2a-xs p2a-muted">
                <IcoLoader className="h-3 w-3 animate-spin" /> Waiting...
              </span>
            </div>
          ) : (
            <>
              <label className="flex min-w-[150px] flex-1 flex-col gap-1 p2a-xs font-semibold p2a-sub">
                Account
                <select
                  data-testid="discovery-sso-account-select"
                  value={accountId}
                  onChange={(e) => {
                    const nextAcc = e.target.value;
                    setAccountId(nextAcc);
                    if (device && nextAcc) void loadRoles(device.device_session_id, nextAcc);
                  }}
                  className="p2a-ctl rounded border"
                >
                  {accounts.map((a) => (
                    <option key={a.account_id} value={a.account_id}>
                      {a.account_name} ({a.account_id})
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex w-44 flex-col gap-1 p2a-xs font-semibold p2a-sub">
                Role
                <select
                  data-testid="discovery-sso-role-select"
                  value={roleName}
                  onChange={(e) => setRoleName(e.target.value)}
                  className="p2a-ctl rounded border"
                >
                  {roles.map((r) => (
                    <option key={r.role_name} value={r.role_name}>
                      {r.role_name}
                    </option>
                  ))}
                </select>
              </label>
              <button
                type="button"
                data-testid="discovery-sso-use-role-btn"
                disabled={busy || !accountId || !roleName}
                onClick={() => void handleAssume()}
                className="p2a-btn-navy rounded px-3 py-1.5 font-semibold"
              >
                {busy ? "Assuming..." : "Use Role"}
              </button>
            </>
          )}
          {err ? <span className="w-full p2a-tdanger">{err}</span> : null}
        </div>
      ) : null}
    </div>
  );
};

export default DiscoveryInlineSsoPanel;

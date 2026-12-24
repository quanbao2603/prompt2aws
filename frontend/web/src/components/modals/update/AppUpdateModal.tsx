import React, { useCallback, useEffect, useRef, useState } from "react";

import type { AppUpdateCheckDto } from "../../../api/services/systemUpdateApi";
import { ModalShell } from "../ModalShell";
import { DismissibleBanner } from "../../shell/DismissibleBanner";
import { IcoCheck, IcoRefresh } from "../../SvgIcon";

export interface AppUpdateModalProps {
  open: boolean;
  initialStatus?: AppUpdateCheckDto | null;
  checkUpdate: (force?: boolean) => Promise<AppUpdateCheckDto>;
  applyUpdate: (opts?: { version?: string; force?: boolean; restart?: boolean }) => Promise<{ status: string; result: { installed_version: string } }>;
  rollbackUpdate: (opts?: { restart?: boolean }) => Promise<{ status: string; result: { restored_binaries: string[] } }>;
  probeServerReady?: () => Promise<boolean>;
  onReloadPage?: () => void;
  onClose: () => void;
}

export const AppUpdateModal: React.FC<AppUpdateModalProps> = ({
  open, initialStatus = null, checkUpdate, applyUpdate, rollbackUpdate,
  probeServerReady, onReloadPage, onClose
}) => {
  const [status, setStatus] = useState<AppUpdateCheckDto | null>(initialStatus);
  const [loading, setLoading] = useState(false);
  const [busyAction, setBusyAction] = useState<"apply" | "rollback" | null>(null);
  const [restarting, setRestarting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);

  const check = useCallback(async (force: boolean) => {
    setLoading(true);
    setError(null);
    try {
      setStatus(await checkUpdate(force));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [checkUpdate]);

  useEffect(() => {
    if (!open) return;
    if (initialStatus) setStatus(initialStatus);
    else void check(false);
  }, [open, initialStatus, check]);

  useEffect(() => () => {
    if (timerRef.current !== null) clearInterval(timerRef.current);
  }, []);

  const waitAndReload = useCallback(() => {
    setRestarting(true);
    if (timerRef.current !== null) clearInterval(timerRef.current);
    timerRef.current = setInterval(() => {
      void (async () => {
        const ready = probeServerReady ? await probeServerReady() : true;
        if (ready) {
          if (timerRef.current !== null) clearInterval(timerRef.current);
          timerRef.current = null;
          onReloadPage?.();
        }
      })();
    }, 800);
  }, [probeServerReady, onReloadPage]);

  const handleApply = async () => {
    setBusyAction("apply");
    setError(null);
    try {
      await applyUpdate({ restart: true });
      waitAndReload();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setBusyAction(null);
    }
  };

  const handleRollback = async () => {
    setBusyAction("rollback");
    setError(null);
    try {
      await rollbackUpdate({ restart: true });
      waitAndReload();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setBusyAction(null);
    }
  };

  if (!open) return null;

  return (
    <ModalShell
      open={open}
      onClose={restarting ? () => undefined : onClose}
      ariaLabel="Check for Updates"
      closeLabel="Close update modal"
      testId="app-update-modal"
      icon={<IcoRefresh className="h-4 w-4 p2a-tok" />}
      title={<span>Check for Updates</span>}
      headerRight={
        <button
          type="button"
          data-testid="update-check-again-btn"
          disabled={loading || restarting || busyAction !== null}
          onClick={() => void check(true)}
          className="p2a-cbtn"
        >
          <IcoRefresh className="h-3 w-3" /> Check Again
        </button>
      }
    >
      <div className="p2a-s2 overflow-y-auto p-4 text-xs">
        {error ? <DismissibleBanner tone="danger" onDismiss={() => setError(null)}>{error}</DismissibleBanner> : null}

        {restarting ? (
          <div data-testid="update-restarting-state" className="p2a-badge-success rounded-lg border p-3">
            <div className="font-semibold">Applying update &amp; restarting server...</div>
            <p className="mt-1">
              Waiting for updated server to come back online. Page will reload automatically with your open document preserved.
            </p>
          </div>
        ) : !status ? (
          <p data-testid="update-loading" className="p2a-muted py-4 text-center">
            {loading ? "Checking latest release..." : "Update status unavailable."}
          </p>
        ) : (
          <div className="p2a-s2">
            <div className="flex flex-wrap items-center gap-2">
              {status.offline ? (
                <span data-testid="update-offline-badge" className="p2a-chip font-semibold">Offline / Unreachable</span>
              ) : status.disabled ? (
                <span data-testid="update-disabled-badge" className="p2a-chip font-semibold">Auto-Check Disabled</span>
              ) : status.update_available ? (
                <span data-testid="update-available-badge" className="p2a-badge-success rounded border px-2 py-0.5 font-semibold">
                  Update Available: {status.latest_version}
                </span>
              ) : (
                <span data-testid="update-current-badge" className="p2a-badge-success rounded border px-2 py-0.5 font-semibold">
                  <IcoCheck className="mr-1 inline h-3 w-3" />Up to Date
                </span>
              )}
              <span data-testid="update-current-version" className="p2a-chip">current: v{status.current_version}</span>
              <span className="p2a-chip">target: {status.target}</span>
            </div>

            <p data-testid="update-status-message" className="p2a-sub">{status.status_message}</p>

            <div data-testid="update-data-safety-box" className="p2a-card p2a-s1 rounded-lg border p-3">
              <div className="font-semibold">Zero Data Loss Guarantee</div>
              <p className="p2a-sub mt-1">
                Before restarting, <code>prompt2aws-server</code> automatically runs <code>PRAGMA wal_checkpoint(TRUNCATE)</code> on SQLite.
                All diagrams (<code>.prompt2aws/prompt2aws.sqlite</code>), version history, and OS Keyring API keys are preserved intact.
                Temporary RAM-only session BYOK keys reset after restart.
              </p>
            </div>

            {status.release_notes ? (
              <div className="p2a-card p2a-s1 rounded-lg border p-3">
                <div className="mb-1 font-semibold">Release Notes</div>
                <pre className="p2a-sub max-h-32 overflow-y-auto font-mono text-[11px] whitespace-pre-wrap">{status.release_notes}</pre>
              </div>
            ) : null}

            {status.install_dir ? (
              <div className="p2a-muted font-mono text-[11px]">Install dir: {status.install_dir}</div>
            ) : null}

            <div className="flex flex-wrap items-center gap-2 pt-1">
              {status.update_available && status.can_self_update ? (
                <button
                  type="button"
                  data-testid="update-apply-btn"
                  disabled={busyAction !== null || loading}
                  onClick={() => void handleApply()}
                  className="p2a-btn-navy p2a-sm"
                >
                  <IcoRefresh className="h-3 w-3" /> Update &amp; Restart
                </button>
              ) : null}
              {status.rollback_available ? (
                <button
                  type="button"
                  data-testid="update-rollback-btn"
                  disabled={busyAction !== null || loading}
                  onClick={() => void handleRollback()}
                  className="p2a-btn-amber p2a-sm"
                >
                  Rollback Previous Version
                </button>
              ) : null}
              {status.release_url ? (
                <a href={status.release_url} target="_blank" rel="noreferrer" className="p2a-cbtn p2a-sm ml-auto">
                  View GitHub Release
                </a>
              ) : null}
            </div>

            {!status.can_self_update && status.update_available ? (
              <div className="p2a-card p2a-s1 rounded-md border p-2 font-mono text-[11px]">
                {status.target.includes("windows")
                  ? "irm https://raw.githubusercontent.com/quanbao2603/prompt2aws/main/scripts/install.ps1 | iex"
                  : "curl -fsSL https://raw.githubusercontent.com/quanbao2603/prompt2aws/main/scripts/install.sh | sh"}
              </div>
            ) : null}
          </div>
        )}
      </div>
    </ModalShell>
  );
};

export default AppUpdateModal;

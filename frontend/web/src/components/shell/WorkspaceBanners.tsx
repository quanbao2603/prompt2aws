import React, { useEffect, useState } from "react";

import { DismissibleBanner } from "./DismissibleBanner";
import { IcoAlert, IcoRefresh, IcoX } from "../SvgIcon";

import type { ExternalUpdateNotice } from "../../hooks/useMcpInbox";

interface WorkspaceBannersProps {
  browserOffline: boolean;
  banner: { kind: "info" | "error"; text: string; code?: string } | null;
  externalUpdate?: ExternalUpdateNotice | null;
  onRetry: () => void;
  onReloadSession?: () => void;
  onDismiss: () => void;
  onReloadExternalUpdate?: () => void;
  onDismissExternalUpdate?: () => void;
}

const alertRow = (p: {
  cls: string;
  role: "alert" | "status";
  live: "assertive" | "polite";
  testId: string;
  text: string;
  actionLabel: string;
  onAction?: () => void;
  dismissLabel: string;
  onDismiss?: () => void;
}) => (
  <div role={p.role} aria-live={p.live} data-testid={p.testId} className={`${p.cls} flex items-center justify-between border-b px-4 py-1.5 text-xs`}>
    <div className="flex items-center gap-1.5">
      <IcoAlert className="h-3.5 w-3.5 shrink-0" />
      <span>{p.text}</span>
    </div>
    <div className="flex items-center gap-1.5">
      <button type="button" onClick={p.onAction} className="p2a-cbtn py-0.5 font-semibold">
        <IcoRefresh className="h-3 w-3" /> {p.actionLabel}
      </button>
      <button type="button" onClick={p.onDismiss} aria-label={p.dismissLabel} className="rounded p-0.5 opacity-70 hover:opacity-100">
        <IcoX className="h-3.5 w-3.5" />
      </button>
    </div>
  </div>
);

export const WorkspaceBanners: React.FC<WorkspaceBannersProps> = ({
  browserOffline,
  banner,
  externalUpdate,
  onRetry,
  onReloadSession,
  onDismiss,
  onReloadExternalUpdate,
  onDismissExternalUpdate
}) => {
  const [offlineDismissed, setOfflineDismissed] = useState(false);
  useEffect(() => {
    if (!browserOffline) setOfflineDismissed(false);
  }, [browserOffline]);
  return (
  <>
    {browserOffline && !offlineDismissed ? (
      <DismissibleBanner
        tone="warning"
        role="status"
        className="rounded-none border-x-0 border-t-0 px-4 py-1.5"
        dismissLabel="Dismiss offline notification"
        onDismiss={() => setOfflineDismissed(true)}
      >
        <span className="flex items-center gap-1.5">
          <IcoAlert className="h-3.5 w-3.5 shrink-0" />
          Browser offline — local Rust engine, canvas editing, validation and offline exports remain available.
        </span>
      </DismissibleBanner>
    ) : null}

    {banner?.kind === "error"
      ? alertRow({
          cls: "p2a-badge-danger",
          role: "alert",
          live: "assertive",
          testId: "status-banner",
          text: banner.text,
          actionLabel: banner.code === "SESSION_EXPIRED" ? "Reload Session" : "Retry",
          onAction:
            banner.code === "SESSION_EXPIRED"
              ? onReloadSession ?? (() => window.location.reload())
              : onRetry,
          dismissLabel: "Dismiss notification",
          onDismiss
        })
      : banner ? (
      <div role="status" aria-live="polite" data-testid="status-banner" className="sr-only">
        {banner.text}
      </div>
    ) : null}
    {externalUpdate
      ? alertRow({
          cls: "p2a-btn-accent",
          role: "status",
          live: "polite",
          testId: "external-update-banner",
          text: `Document changed externally (r${externalUpdate.fromRevision} -> r${externalUpdate.toRevision}) by MCP/CLI`,
          actionLabel: "Reload Latest",
          onAction: onReloadExternalUpdate,
          dismissLabel: "Dismiss external update notification",
          onDismiss: onDismissExternalUpdate
        })
      : null}
  </>
  );
};

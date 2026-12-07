import React from "react";
import { AlertCircle, RefreshCw, WifiOff, X } from "lucide-react";

import type { ExternalUpdateNotice } from "../hooks/useMcpInbox";

interface WorkspaceBannersProps {
  browserOffline: boolean;
  banner: { kind: "info" | "error"; text: string } | null;
  externalUpdate?: ExternalUpdateNotice | null;
  onRetry: () => void;
  onDismiss: () => void;
  onReloadExternalUpdate?: () => void;
  onDismissExternalUpdate?: () => void;
}

export const WorkspaceBanners: React.FC<WorkspaceBannersProps> = ({
  browserOffline,
  banner,
  externalUpdate,
  onRetry,
  onDismiss,
  onReloadExternalUpdate,
  onDismissExternalUpdate
}) => (
  <>
    {browserOffline ? (
      <div
        role="status"
        aria-live="polite"
        className="p2a-btn-accent flex items-center justify-between border-b px-4 py-1.5 text-xs"
      >
        <span className="flex items-center gap-1.5">
          <WifiOff className="h-3.5 w-3.5 shrink-0" />
          Browser offline — local Rust engine, canvas editing, validation and offline exports remain
          available.
        </span>
      </div>
    ) : null}

    {banner?.kind === "error" ? (
      <div
        role="alert"
        aria-live="assertive"
        data-testid="status-banner"
        className="p2a-badge-danger flex items-center justify-between border-b px-4 py-1.5 text-xs"
      >
        <div className="flex items-center gap-1.5">
          <AlertCircle className="h-3.5 w-3.5 shrink-0" />
          <span>{banner.text}</span>
        </div>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={onRetry}
            className="p2a-card inline-flex items-center gap-1 rounded border px-2 py-0.5 text-[11px] font-semibold"
          >
            <RefreshCw className="h-3 w-3" /> Retry
          </button>
          <button
            type="button"
            onClick={onDismiss}
            aria-label="Dismiss notification"
            className="rounded p-0.5 opacity-70 hover:opacity-100"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    ) : banner ? (
      <div role="status" aria-live="polite" data-testid="status-banner" className="sr-only">
        {banner.text}
      </div>
    ) : null}
    {externalUpdate ? (
      <div
        role="status"
        aria-live="polite"
        data-testid="external-update-banner"
        className="p2a-btn-accent flex items-center justify-between border-b px-4 py-1.5 text-xs"
      >
        <div className="flex items-center gap-1.5">
          <AlertCircle className="h-3.5 w-3.5 shrink-0" />
          <span>
            Document changed externally (r{externalUpdate.fromRevision} -&gt; r
            {externalUpdate.toRevision}) by MCP/CLI
          </span>
        </div>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={onReloadExternalUpdate}
            className="p2a-card inline-flex items-center gap-1 rounded border px-2 py-0.5 text-[11px] font-semibold"
          >
            <RefreshCw className="h-3 w-3" /> Reload Latest
          </button>
          <button
            type="button"
            onClick={onDismissExternalUpdate}
            aria-label="Dismiss external update notification"
            className="rounded p-0.5 opacity-70 hover:opacity-100"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    ) : null}
  </>
);

import React, { useCallback, useEffect, useState } from "react";

import type { McpReadApiPort, McpTokenStatusDto } from "../../api/services/mcpReadApi";
import { IdeCodeView } from "../code/IdeCodeView";
import { ModalShell } from "../modals/ModalShell";
import { DismissibleBanner } from "../shell/DismissibleBanner";
import { IcoCheck, IcoCopy, IcoEye, IcoLock, IcoRefresh } from "../SvgIcon";

export interface McpTokenModalProps {
  open: boolean;
  api: Pick<McpReadApiPort, "getMcpHttpTokenStatus" | "rotateMcpHttpToken">;
  onClose: () => void;
}

const CopyBtn: React.FC<{ copied: boolean; disabled?: boolean; testId?: string; label: string; onClick: () => void }> = ({
  copied, disabled, testId, label, onClick
}) => (
  <button type="button" data-testid={testId} disabled={disabled} onClick={onClick} className="p2a-cbtn shrink-0">
    {copied ? <IcoCheck className="h-3 w-3" /> : <IcoCopy className="h-3 w-3" />}
    {copied ? "Copied" : label}
  </button>
);

export const McpTokenModal: React.FC<McpTokenModalProps> = ({ open, api, onClose }) => {
  const [status, setStatus] = useState<McpTokenStatusDto | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reveal, setReveal] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try { setStatus(await api.getMcpHttpTokenStatus()); }
    catch (err) { setError(err instanceof Error ? err.message : String(err)); }
    finally { setLoading(false); }
  }, [api]);

  useEffect(() => {
    if (!open) { setReveal(false); setCopied(null); return; }
    void load();
  }, [open, load]);

  const handleRotate = async () => {
    setLoading(true);
    setError(null);
    try { setStatus(await api.rotateMcpHttpToken()); setCopied(null); }
    catch (err) { setError(err instanceof Error ? err.message : String(err)); }
    finally { setLoading(false); }
  };

  const copy = async (k: string, val: string) => {
    try { await navigator.clipboard?.writeText(val); setCopied(k); }
    catch { setError("Clipboard unavailable."); }
  };

  if (!open) return null;
  const tok = status?.token ?? "";
  const snippet = status?.enabled && status.endpoint_url && tok
    ? JSON.stringify({ mcpServers: { prompt2aws: { url: status.endpoint_url, headers: { Authorization: `Bearer ${tok}` } } } }, null, 2)
    : "";

  return (
    <ModalShell
      open={open} onClose={onClose} ariaLabel="MCP HTTP Endpoint and Token"
      closeLabel="Close MCP HTTP Token panel" testId="mcp-token-modal"
      icon={<IcoLock className="h-4 w-4 p2a-aws" />} title={<span>MCP HTTP Endpoint &amp; Token</span>}
      headerRight={
        <button type="button" data-testid="mcp-token-refresh-btn" disabled={loading} onClick={() => void load()} className="p2a-cbtn">
          <IcoRefresh className="h-3 w-3" /> Refresh
        </button>
      }
    >
      <div className="p2a-s2 overflow-y-auto p-4 text-xs">
        {error ? <DismissibleBanner tone="danger" onDismiss={() => setError(null)}>{error}</DismissibleBanner> : null}
        {!status ? (
          <p className="p2a-muted py-4 text-center">{loading ? "Loading..." : "Unavailable."}</p>
        ) : !status.enabled ? (
          <div data-testid="mcp-token-disabled" className="p2a-card p2a-s1 rounded-lg border p-3">
            <div className="font-semibold">Streamable HTTP /mcp is disabled</div>
            <p className="p2a-sub">Run <code>prompt2aws-server --enable-mcp-http</code> (optional <code>--mcp-http-token-env</code>, <code>--mcp-http-token-file</code>, <code>--enable-mcp-apps</code>).</p>
          </div>
        ) : (
          <div className="p2a-s2">
            <div className="flex flex-wrap items-center gap-2">
              <span data-testid="mcp-token-enabled-badge" className="p2a-badge-success rounded border px-2 py-0.5 font-semibold">Enabled ({status.protocol_version})</span>
              <span className="p2a-chip">source: {status.token_source ?? "generated"}</span>
              <span className="p2a-chip">apps: {status.mcp_apps_enabled ? "on" : "off"}</span>
            </div>
            <div className="p2a-card p2a-s1 rounded-lg border p-3">
              <div className="font-semibold">Endpoint</div>
              <div className="flex items-center justify-between gap-2">
                <code data-testid="mcp-endpoint-url" className="break-words font-mono">{status.endpoint_url}</code>
                {status.endpoint_url ? <CopyBtn copied={copied === "url"} label="Copy" onClick={() => void copy("url", status.endpoint_url!)} /> : null}
              </div>
            </div>
            <div className="p2a-card p2a-s1 rounded-lg border p-3">
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold">Token (RAM-only)</span>
                <span className="p2a-muted p2a-xs">Exp: {status.expires_at_epoch_secs ? new Date(status.expires_at_epoch_secs * 1000).toLocaleString() : "—"}</span>
              </div>
              <div className="flex items-center gap-1.5">
                <input type={reveal ? "text" : "password"} readOnly aria-label="MCP HTTP Bearer Token" data-testid="mcp-token-value" value={tok} className="p2a-input min-w-0 flex-1 rounded border px-2 py-1 font-mono text-xs" />
                <button type="button" data-testid="mcp-token-reveal-btn" onClick={() => setReveal((v) => !v)} className="p2a-cbtn shrink-0">
                  <IcoEye className="h-3 w-3" /> {reveal ? "Hide" : "Show"}
                </button>
                <CopyBtn copied={copied === "token"} disabled={!tok} testId="mcp-token-copy-btn" label="Copy Token" onClick={() => tok && void copy("token", tok)} />
                <button type="button" data-testid="mcp-token-rotate-btn" disabled={loading} onClick={() => void handleRotate()} className="p2a-btn-amber shrink-0">
                  <IcoRefresh className="h-3 w-3" /> Rotate Token
                </button>
              </div>
              <p className="p2a-muted p2a-xs">300s RAM grace; restart reloads env/file.</p>
            </div>
            {snippet ? (
              <div className="p2a-card p2a-s1 rounded-lg border p-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="font-semibold">Config JSON</span>
                  <CopyBtn copied={copied === "snippet"} testId="mcp-token-copy-snippet-btn" label="Copy JSON" onClick={() => void copy("snippet", snippet)} />
                </div>
                <IdeCodeView
                  code={reveal ? snippet : snippet.replace(tok, "•".repeat(16))}
                  language="json"
                  showLineNumbers={false}
                  compact
                  className="max-h-36 rounded"
                />
              </div>
            ) : null}
          </div>
        )}
      </div>
    </ModalShell>
  );
};

export default McpTokenModal;

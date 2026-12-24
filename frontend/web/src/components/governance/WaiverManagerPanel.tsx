import React, { useState } from "react";

import type { GovernanceApiPort } from "../../api/client";
import type { PolicyWaiver, WorkspaceWaiversResponse } from "../../api/types";
import { IcoCheck, IcoShield, IcoTrash, IcoX } from "../SvgIcon";
import { createWaiverDraftFromPolicy, WAIVER_DEFAULTS, type WaiverPresetDraft } from "./promptPreset";

export type WaiverDraft = WaiverPresetDraft;

export interface WaiverManagerPanelProps {
  api: GovernanceApiPort;
  docId: string;
  docRevision: number;
  snapshot: WorkspaceWaiversResponse | null;
  draft: WaiverDraft | null;
  onSetDraft: (d: WaiverDraft | null) => void;
  onMutated: (next: WorkspaceWaiversResponse) => void;
  onError: (msg: string) => void;
}

export const WaiverManagerPanel: React.FC<WaiverManagerPanelProps> = ({
  api,
  docId,
  docRevision,
  snapshot,
  draft,
  onSetDraft,
  onMutated,
  onError
}) => {
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [setupOpen, setSetupOpen] = useState(false);

  if (!snapshot) return null;

  const submitDraft = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!draft || !confirmed) return;
    if (!draft.finding_id.trim() || !draft.reason.trim() || !draft.owner.trim()) {
      onError("Finding ID, reason, and owner are required.");
      return;
    }
    const days = Math.max(WAIVER_DEFAULTS.minDays, Math.min(WAIVER_DEFAULTS.maxDays, Number(draft.days) || WAIVER_DEFAULTS.days));
    const expiresAt = Math.floor(Date.now() / 1000) + days * 86400;
    const payload = {
      ...(draft.waiver_id ? { waiver_id: draft.waiver_id } : {}),
      finding_id: draft.finding_id.trim(),
      reason: draft.reason.trim(),
      owner: draft.owner.trim(),
      expires_at_epoch_secs: expiresAt,
      approved_by: draft.approved_by.trim() || WAIVER_DEFAULTS.approvedBy,
      source_revision: docRevision,
      document_id: docId,
      confirmed: true
    };
    setBusy(true);
    try {
      const res = draft.waiver_id
        ? await api.updateWorkspaceWaiver(draft.waiver_id, payload)
        : await api.createWorkspaceWaiver(payload);
      onSetDraft(null);
      setConfirmed(false);
      onMutated(res);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (wid: string) => {
    setBusy(true);
    try {
      const res = await api.deleteWorkspaceWaiver(wid, true, docId);
      setConfirmDeleteId(null);
      onMutated(res);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  if (!snapshot.configured) {
    return (
      <section data-testid="workspace-waivers-panel" className="p2a-card rounded border p-2">
        <button
          type="button"
          data-testid="waivers-setup-toggle"
          onClick={() => setSetupOpen((v) => !v)}
          className="flex w-full items-center justify-between gap-2 text-left text-sm"
        >
          <span className="flex min-w-0 flex-wrap items-center gap-2">
            <IcoShield className="h-3.5 w-3.5 p2a-tinf" />
            <span className="font-semibold">Workspace Waivers</span>
            <span className="p2a-chip border p2a-bdr px-2 p2a-xs p2a-muted">Not configured</span>
          </span>
          <span className="p2a-btn-card h-7 shrink-0 px-2 text-xs">{setupOpen ? "Hide" : "Setup"}</span>
        </button>
        {setupOpen ? (
          <p data-testid="waivers-setup-help" className="mt-2 p2a-xs p2a-muted">
            Waivers let you temporarily accept specific findings with an owner, reason, and expiry date. Set <code>governance.default_waivers_file</code> in <code>.prompt2aws/mcp-policy.yaml</code> to enable.
          </p>
        ) : null}
      </section>
    );
  }

  return (
    <div data-testid="workspace-waivers-panel" className="p2a-card rounded border p-3 text-xs">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5">
          <IcoShield className="h-3.5 w-3.5 p2a-tinf" />
          <span className="font-bold">Workspace Waivers</span>
          <span className="p2a-chip font-mono p2a-xs">{snapshot.default_waivers_file}</span>
        </div>
        <span className="p2a-xs p2a-muted">{snapshot.waivers.length} configured</span>
      </div>

      {snapshot.configured && draft ? (
        <form data-testid="waiver-editor-form" onSubmit={(e) => void submitDraft(e)} className="p2a-s2 mt-2 rounded border p2a-bdr p2a-bg-s p-2.5">
          <div className="flex items-center justify-between">
            <span className="font-semibold">{draft.waiver_id ? `Edit Waiver ${draft.waiver_id}` : "Create Policy Waiver"}</span>
            <button type="button" onClick={() => { onSetDraft(null); setConfirmed(false); }} aria-label="Cancel waiver" className="p2a-muted p2a-htxt"><IcoX className="h-3.5 w-3.5" /></button>
          </div>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
            <label className="p2a-s1"><span className="p2a-xs p2a-muted">Finding ID</span><input data-testid="waiver-finding-input" value={draft.finding_id} onChange={(e) => onSetDraft({ ...draft, finding_id: e.target.value })} className="p2a-ctl w-full font-mono" /></label>
            <label className="p2a-s1"><span className="p2a-xs p2a-muted">Owner</span><input data-testid="waiver-owner-input" value={draft.owner} onChange={(e) => onSetDraft({ ...draft, owner: e.target.value })} placeholder="secops" className="p2a-ctl w-full" /></label>
            <label className="p2a-s1"><span className="p2a-xs p2a-muted">Expires (days)</span><input data-testid="waiver-days-input" type="number" min="1" max="3650" value={draft.days} onChange={(e) => onSetDraft({ ...draft, days: Number(e.target.value) })} className="p2a-ctl w-full" /></label>
          </div>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            <label className="p2a-s1"><span className="p2a-xs p2a-muted">Reason</span><input data-testid="waiver-reason-input" value={draft.reason} onChange={(e) => onSetDraft({ ...draft, reason: e.target.value })} placeholder="Compensating control or accepted risk..." className="p2a-ctl w-full" /></label>
            <label className="p2a-s1"><span className="p2a-xs p2a-muted">Approved By (audit metadata only, non-signature)</span><input data-testid="waiver-approved-by-input" value={draft.approved_by} onChange={(e) => onSetDraft({ ...draft, approved_by: e.target.value })} placeholder="web_user" className="p2a-ctl w-full" /></label>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
            <label className="flex items-center gap-1.5 p2a-xs p2a-sub">
              <input data-testid="waiver-confirm-checkbox" type="checkbox" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />
              Confirm atomic write (rev {docRevision})
            </label>
            <button type="submit" data-testid="waiver-save-btn" disabled={busy || !confirmed} className="p2a-btn-emerald p2a-sm disabled:opacity-40">
              <IcoCheck className="h-3 w-3" /> {busy ? "Saving..." : "Save Waiver"}
            </button>
          </div>
        </form>
      ) : null}

      {snapshot.configured && snapshot.waivers.length > 0 ? (
        <div className="p2a-s1 mt-2">
          {snapshot.waivers.map((w: PolicyWaiver) => (
            <div key={w.waiver_id} data-testid={`waiver-row-${w.waiver_id}`} className="flex flex-wrap items-center justify-between gap-2 rounded border p2a-bdr px-2 py-1.5">
              <div className="min-w-0">
                <span className="font-mono font-semibold">{w.waiver_id}</span>
                <span className="mx-1.5 p2a-muted">→</span>
                <span className="font-mono p2a-tinf">{w.finding_id}</span>
                <span className="ml-2 p2a-sub">{w.reason}</span>
                <div className="p2a-xs p2a-muted">
                  Owner: {w.owner} &bull; Audit ref: {w.approved_by} (metadata) &bull; rev {w.source_revision} &bull; exp {new Date(w.expires_at_epoch_secs * 1000).toISOString().slice(0, 10)}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  data-testid={`waiver-edit-${w.waiver_id}`}
                  onClick={() => {
                    setConfirmed(false);
                    onSetDraft(createWaiverDraftFromPolicy(w));
                  }}
                  className="p2a-btn-card p2a-xs"
                >
                  Edit
                </button>
                {confirmDeleteId === w.waiver_id ? (
                  <>
                    <button type="button" data-testid={`waiver-delete-confirm-${w.waiver_id}`} disabled={busy} onClick={() => void handleDelete(w.waiver_id)} className="p2a-badge-danger rounded border px-1.5 py-0.5 p2a-xs font-semibold">Confirm</button>
                    <button type="button" onClick={() => setConfirmDeleteId(null)} className="p2a-btn-card p2a-xs">Cancel</button>
                  </>
                ) : (
                  <button type="button" data-testid={`waiver-delete-${w.waiver_id}`} onClick={() => setConfirmDeleteId(w.waiver_id)} className="p2a-btn-card p2a-xs p2a-terr">
                    <IcoTrash className="h-3 w-3" /> Delete
                  </button>
                )}
              </div>
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
};

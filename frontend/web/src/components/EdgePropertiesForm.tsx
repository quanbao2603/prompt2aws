import React, { useEffect, useState } from "react";

import type { EdgeChangesPayload, EdgeDirectionValue, EdgeRelationValue, EdgeSemanticStylePayload, TopologyEdge } from "../api/types";

export interface EdgePropertiesFormProps {
  edge: TopologyEdge;
  reverseConflictId?: string | null;
  busy: boolean;
  onUpdateEdge: (edgeId: string, changes: EdgeChangesPayload) => void;
  onReverseEdge: (edgeId: string) => void;
  onResetWaypoints: (edgeId: string) => void;
  onDeleteEdge: (edgeId: string) => void;
}

const RELATIONS: ReadonlyArray<EdgeRelationValue> = [
  "traffic", "data_read", "data_write", "event_trigger", "deploy", "monitoring", "auth"
];

const readStyle = (style: TopologyEdge["style"]): EdgeSemanticStylePayload =>
  typeof style === "object" && style !== null
    ? { dashed: Boolean(style.dashed), animated: Boolean(style.animated), ...(style.emphasis ? { emphasis: style.emphasis } : {}) }
    : { dashed: style === "dashed", animated: false };

export const EdgePropertiesForm: React.FC<EdgePropertiesFormProps> = ({
  edge, reverseConflictId = null, busy, onUpdateEdge, onReverseEdge, onResetWaypoints, onDeleteEdge
}) => {
  const [label, setLabel] = useState(edge.label ?? "");
  const initSt = readStyle(edge.style);
  const [dashed, setDashed] = useState(Boolean(initSt.dashed));
  const [animated, setAnimated] = useState(Boolean(initSt.animated));

  useEffect(() => {
    setLabel(edge.label ?? "");
    const st = readStyle(edge.style);
    setDashed(Boolean(st.dashed));
    setAnimated(Boolean(st.animated));
  }, [edge]);

  const dir = (edge.direction ?? "one_way").toLowerCase() as EdgeDirectionValue;
  const rel = (edge.relation ?? "") as EdgeRelationValue | "";

  const commitLabel = () => {
    const next = label.trim() || null;
    if (next !== (edge.label ?? null)) onUpdateEdge(edge.id, { label: next });
  };
  const commitStyle = (d: boolean, a: boolean) =>
    onUpdateEdge(edge.id, { style: { ...readStyle(edge.style), dashed: d, animated: a } });

  const lblCls = "mb-0.5 block text-[11px] font-medium text-[var(--p2a-text-secondary)]";
  const inpCls = "p2a-input w-full rounded border px-2 py-1 text-xs";

  return (
    <form onSubmit={(e) => { e.preventDefault(); commitLabel(); }} className="space-y-2">
      <div className="flex items-center justify-between gap-2 rounded bg-[var(--p2a-surface-subtle)] px-2 py-1 text-[11px]">
        <span className="truncate font-mono" data-testid="edge-endpoints">{edge.from} → {edge.to}</span>
        <button
          type="button"
          data-testid="edge-reverse-btn"
          disabled={busy}
          onClick={() => onReverseEdge(edge.id)}
          className="p2a-card shrink-0 rounded border px-1.5 py-0.5 text-[10px] font-medium hover:border-[#FF9900] disabled:opacity-40"
        >
          Reverse From ↔ To
        </button>
      </div>
      {reverseConflictId ? <p data-testid="edge-reverse-conflict-warning" className="text-[10px] text-amber-500">Conflicts with "{reverseConflictId}" (APP_DUPLICATE_EDGE).</p> : null}
      <div>
        <label className={lblCls}>Label</label>
        <input
          type="text"
          aria-label="Label"
          data-testid="edge-label-input"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          onBlur={commitLabel}
          placeholder="HTTPS 443..."
          className={inpCls}
        />
      </div>
      <div className="flex gap-2">
        <div className="flex-1">
          <label className={lblCls}>Direction</label>
          <select
            aria-label="Direction"
            data-testid="edge-direction-select"
            value={dir}
            disabled={busy}
            onChange={(e) => onUpdateEdge(edge.id, { direction: e.target.value as EdgeDirectionValue })}
            className={inpCls}
          >
            <option value="one_way" className="p2a-option">one_way</option>
            <option value="bidirectional" className="p2a-option">bidirectional</option>
            <option value="none" className="p2a-option">none</option>
          </select>
        </div>
        <div className="flex-1">
          <label className={lblCls}>Relation</label>
          <select
            aria-label="Relation"
            data-testid="edge-relation-select"
            value={rel}
            disabled={busy}
            onChange={(e) => onUpdateEdge(edge.id, { relation: e.target.value ? (e.target.value as EdgeRelationValue) : null })}
            className={inpCls}
          >
            <option value="" className="p2a-option">(Default)</option>
            {RELATIONS.map((r) => <option key={r} value={r} className="p2a-option">{r}</option>)}
          </select>
        </div>
      </div>
      <div className="flex items-center gap-4 text-[11px]">
        <label className="flex items-center gap-1.5">
          <input type="checkbox" aria-label="Dashed" data-testid="edge-dashed-checkbox" checked={dashed} disabled={busy} onChange={(e) => { setDashed(e.target.checked); commitStyle(e.target.checked, animated); }} />
          Dashed
        </label>
        <label className="flex items-center gap-1.5">
          <input type="checkbox" aria-label="Animated" data-testid="edge-animated-checkbox" checked={animated} disabled={busy} onChange={(e) => { setAnimated(e.target.checked); commitStyle(dashed, e.target.checked); }} />
          Animated
        </label>
      </div>
      <div className="flex flex-wrap items-center gap-1.5 pt-1">
        <button type="submit" disabled={busy} className="rounded bg-[#232F3E] px-2.5 py-1 text-[11px] font-semibold text-white disabled:opacity-40">
          Save
        </button>
        <button type="button" data-testid="edge-reset-waypoints-btn" disabled={busy} onClick={() => onResetWaypoints(edge.id)} className="p2a-card rounded border px-2 py-1 text-[11px] font-medium disabled:opacity-40">
          Reset Waypoints
        </button>
        <button type="button" data-testid="edge-delete-btn" disabled={busy} onClick={() => onDeleteEdge(edge.id)} className="p2a-btn-danger ml-auto rounded border px-2 py-1 text-[11px] font-medium disabled:opacity-40">
          Delete Edge
        </button>
      </div>
    </form>
  );
};

export default EdgePropertiesForm;

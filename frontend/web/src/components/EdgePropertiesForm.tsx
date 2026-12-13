import React, { useEffect, useRef, useState } from "react";

import type {
  EdgeChangesPayload,
  EdgeDirectionValue,
  EdgeRelationValue,
  EdgeRoutingStyleValue,
  EdgeSemanticStylePayload,
  TopologyEdge
} from "../api/types";

export interface EdgePropertiesFormProps {
  edge: TopologyEdge;
  routingStyle?: EdgeRoutingStyleValue | null;
  reverseConflictId?: string | null;
  busy: boolean;
  edgeDescriptionSupported?: boolean;
  maxEdgeDescriptionBytes?: number;
  onUpdateEdge: (edgeId: string, changes: EdgeChangesPayload) => void;
  onUpdateEdgeRouting?: (edgeId: string, routingStyle: EdgeRoutingStyleValue | null) => void;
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
  edge, routingStyle = null, reverseConflictId = null, busy, edgeDescriptionSupported = true, maxEdgeDescriptionBytes = 16384,
  onUpdateEdge, onUpdateEdgeRouting, onReverseEdge, onResetWaypoints, onDeleteEdge
}) => {
  const [label, setLabel] = useState(edge.label ?? "");
  const [description, setDescription] = useState(edge.description ?? "");
  const committedTextRef = useRef<{ id: string; label: string | null; description: string | null }>({
    id: edge.id,
    label: edge.label ?? null,
    description: edge.description ?? null
  });
  const initSt = readStyle(edge.style);
  const [dashed, setDashed] = useState(Boolean(initSt.dashed));
  const [animated, setAnimated] = useState(Boolean(initSt.animated));

  useEffect(() => {
    const nextLabel = edge.label ?? null;
    const nextDesc = edge.description ?? null;
    setLabel(nextLabel ?? "");
    setDescription(nextDesc ?? "");
    committedTextRef.current = { id: edge.id, label: nextLabel, description: nextDesc };
    const st = readStyle(edge.style);
    setDashed(Boolean(st.dashed));
    setAnimated(Boolean(st.animated));
  }, [edge]);

  const dir = (edge.direction ?? "one_way").toLowerCase() as EdgeDirectionValue;
  const rel = (edge.relation ?? "") as EdgeRelationValue | "";
  const descBytes = description.trim() ? new TextEncoder().encode(description.trim()).length : 0;
  const descTooLarge = descBytes > maxEdgeDescriptionBytes;

  const commitTextFields = () => {
    if (descTooLarge) return;
    const nextLabel = label.trim() || null;
    const nextDesc = description.trim() || null;
    const prev = committedTextRef.current;
    const changes: EdgeChangesPayload = {};
    if (nextLabel !== prev.label) changes.label = nextLabel;
    if (edgeDescriptionSupported && nextDesc !== prev.description) changes.description = nextDesc;
    if (Object.keys(changes).length === 0) return;
    committedTextRef.current = {
      id: edge.id,
      label: nextLabel,
      description: edgeDescriptionSupported ? nextDesc : prev.description
    };
    onUpdateEdge(edge.id, changes);
  };
  const commitStyle = (d: boolean, a: boolean) =>
    onUpdateEdge(edge.id, { style: { ...readStyle(edge.style), dashed: d, animated: a } });

  const lblCls = "p2a-lbl";
  const inpCls = "p2a-input w-full rounded border px-2 py-1 text-xs";

  return (
    <form onSubmit={(e) => { e.preventDefault(); commitTextFields(); }} className="p2a-s2">
      <div className="flex items-center justify-between gap-2 rounded p2a-bg-s px-2 py-1 p2a-sm">
        <span className="truncate font-mono" data-testid="edge-endpoints">{edge.from} → {edge.to}</span>
        <button
          type="button"
          data-testid="edge-reverse-btn"
          disabled={busy}
          onClick={() => onReverseEdge(edge.id)}
          className="p2a-cbtn shrink-0 py-0.5 p2a-xs"
        >
          Reverse From ↔ To
        </button>
      </div>
      {reverseConflictId ? <p data-testid="edge-reverse-conflict-warning" className="p2a-xs text-amber-500">Conflicts with "{reverseConflictId}" (APP_DUPLICATE_EDGE).</p> : null}
      <div>
        <label className={lblCls}>Label</label>
        <input
          type="text"
          aria-label="Label"
          data-testid="edge-label-input"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          onBlur={commitTextFields}
          placeholder="HTTPS 443..."
          className={inpCls}
        />
      </div>
      <div>
        <label className={lblCls}>Description</label>
        <textarea
          aria-label="Description"
          data-testid="edge-description-input"
          rows={3}
          value={description}
          disabled={busy || !edgeDescriptionSupported}
          onChange={(e) => setDescription(e.target.value)}
          onBlur={commitTextFields}
          placeholder={edgeDescriptionSupported ? "Protocol, API call, IAM/security notes..." : "Edge description unsupported by peer"}
          className={inpCls}
        />
        {descTooLarge ? (
          <p data-testid="edge-description-limit-error" className="p2a-xs p2a-terr">
            Description exceeds {maxEdgeDescriptionBytes} UTF-8 bytes ({descBytes}).
          </p>
        ) : null}
      </div>
      <div className="flex gap-2">
        <div className="flex-1">
          <label className={lblCls}>Direction</label>
          <select aria-label="Direction" data-testid="edge-direction-select" value={dir} disabled={busy} onChange={(e) => onUpdateEdge(edge.id, { direction: e.target.value as EdgeDirectionValue })} className={inpCls}>
            {(["one_way", "bidirectional", "none"] as const).map((v) => <option key={v} value={v} className="p2a-option">{v}</option>)}
          </select>
        </div>
        <div className="flex-1">
          <label className={lblCls}>Relation</label>
          <select aria-label="Relation" data-testid="edge-relation-select" value={rel} disabled={busy} onChange={(e) => onUpdateEdge(edge.id, { relation: e.target.value ? (e.target.value as EdgeRelationValue) : null })} className={inpCls}>
            <option value="" className="p2a-option">(Default)</option>
            {RELATIONS.map((r) => <option key={r} value={r} className="p2a-option">{r}</option>)}
          </select>
        </div>
      </div>
      <div>
        <label className={lblCls}>Route Style</label>
        <select
          aria-label="Route Style"
          data-testid="edge-routing-style-select"
          value={routingStyle ?? ""}
          disabled={busy || !onUpdateEdgeRouting}
          onChange={(e) => {
            const v = e.target.value;
            onUpdateEdgeRouting?.(edge.id, v ? (v as EdgeRoutingStyleValue) : null);
          }}
          className={inpCls}
        >
          <option value="" className="p2a-option">Page Default</option>
          <option value="orthogonal" className="p2a-option">Orthogonal</option>
          <option value="smooth_step" className="p2a-option">Smooth Step</option>
          <option value="bezier" className="p2a-option">Curved (Bezier)</option>
          <option value="straight" className="p2a-option">Straight</option>
        </select>
      </div>
      <div className="flex items-center gap-4 p2a-sm">
        {([
          ["Dashed", "edge-dashed-checkbox", dashed, (c: boolean) => { setDashed(c); commitStyle(c, animated); }],
          ["Animated", "edge-animated-checkbox", animated, (c: boolean) => { setAnimated(c); commitStyle(dashed, c); }]
        ] as const).map(([lbl, tid, val, fn]) => (
          <label key={lbl} className="flex items-center gap-1.5">
            <input type="checkbox" aria-label={lbl} data-testid={tid} checked={val} disabled={busy} onChange={(e) => fn(e.target.checked)} />
            {lbl}
          </label>
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-1.5 pt-1">
        <button type="submit" disabled={busy || descTooLarge} className="p2a-btn-navy p2a-sm">
          Save
        </button>
        <button type="button" data-testid="edge-reset-waypoints-btn" disabled={busy} onClick={() => onResetWaypoints(edge.id)} className="p2a-btn-card p2a-sm">
          Reset Waypoints
        </button>
        <button type="button" data-testid="edge-delete-btn" disabled={busy} onClick={() => onDeleteEdge(edge.id)} className="p2a-btn-danger ml-auto rounded border px-2 py-1 p2a-sm font-medium disabled:opacity-40">
          Delete Edge
        </button>
      </div>
    </form>
  );
};

export default EdgePropertiesForm;

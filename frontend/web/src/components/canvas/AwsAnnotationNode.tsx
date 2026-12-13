import React, { useContext, useState } from "react";
import type { NodeProps } from "@xyflow/react";

import type { AwsAnnotationNodeData } from "../../canvas/viewModel";
import { CanvasInlineRenameContext, CanvasThemeContext } from "./canvasContext";

export const AwsAnnotationNode: React.FC<NodeProps> = ({ id, data, selected }) => {
  const d = data as AwsAnnotationNodeData;
  const { resolvedTheme } = useContext(CanvasThemeContext);
  const inlineRename = useContext(CanvasInlineRenameContext);
  const isDark = resolvedTheme === "dark";
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(d.text);
  const canEdit = Boolean(inlineRename?.onUpdateAnnotationText && !inlineRename.disabled);
  const lines = Array.isArray(d.lines) && d.lines.length > 0 ? d.lines : d.text.split("\n");

  const startEdit = (ev: React.MouseEvent) => {
    if (!canEdit) return;
    ev.stopPropagation();
    ev.preventDefault();
    setDraft(d.text);
    setEditing(true);
  };

  const commitEdit = () => {
    setEditing(false);
    const trimmed = draft.trim();
    if (trimmed && trimmed !== d.text) {
      inlineRename?.onUpdateAnnotationText?.(id, trimmed);
    }
  };

  const kindCls =
    d.kind === "legend"
      ? isDark
        ? "border border-slate-600 bg-slate-900/95 text-slate-100"
        : "border border-slate-300 bg-white/95 text-slate-800"
      : d.kind === "callout"
        ? isDark
          ? "border border-sky-500/60 border-l-4 border-l-sky-400 bg-sky-950/75 text-sky-100"
          : "border border-sky-300 border-l-4 border-l-sky-600 bg-sky-50/95 text-slate-900"
        : isDark
          ? "border border-amber-500/70 bg-amber-950/75 text-amber-100"
          : "border border-amber-400 bg-amber-50/95 text-amber-950";

  return (
    <div
      data-testid={`annotation-node-${id}`}
      data-annotation-kind={d.kind}
      onDoubleClick={startEdit}
      className={`relative flex h-full w-full cursor-grab flex-col overflow-hidden rounded p2a-sh active:cursor-grabbing ${kindCls} ${
        selected ? "p2a-ring outline-amber-500" : ""
      }`}
    >
      {d.kind === "note" ? (
        <span
          aria-hidden="true"
          className={`pointer-events-none absolute top-0 right-0 h-2.5 w-2.5 border-b border-l ${
            isDark ? "border-amber-500/70 bg-amber-900/80" : "border-amber-400 bg-amber-200/80"
          }`}
        />
      ) : null}

      {d.kind === "legend" ? (
        <div
          className={`border-b px-2 py-0.5 text-[9px] font-bold tracking-wider uppercase ${
            isDark ? "border-slate-700 bg-slate-800/80 text-slate-200" : "border-slate-200 bg-slate-100 text-slate-700"
          }`}
        >
          LEGEND
        </div>
      ) : d.kind === "callout" ? (
        <div
          className={`px-2 pt-1 text-[9px] font-bold tracking-wider uppercase ${
            isDark ? "text-sky-300" : "text-sky-700"
          }`}
        >
          CALLOUT
        </div>
      ) : null}

      <div className={`flex-1 px-2 py-1 text-[10px] leading-snug ${d.kind === "legend" ? "text-left font-mono" : "text-left"}`}>
        {editing ? (
          <textarea
            autoFocus
            rows={Math.max(2, lines.length)}
            aria-label={`Edit annotation ${id}`}
            data-testid={`annotation-inline-input-${id}`}
            value={draft}
            onClick={(e) => e.stopPropagation()}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={commitEdit}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.stopPropagation();
                setEditing(false);
              } else if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                e.preventDefault();
                commitEdit();
              }
            }}
            className="nodrag nowheel h-full w-full resize-none rounded border border-amber-400 bg-transparent p-0.5 text-[10px] leading-snug focus:outline-none"
          />
        ) : (
          <div className="whitespace-pre-wrap break-words">
            {lines.map((line, i) => (
              <div key={i}>{line}</div>
            ))}
          </div>
        )}
      </div>

      {d.attach_to ? (
        <div
          data-testid={`annotation-attach-${id}`}
          className={`truncate border-t px-2 py-0.5 text-[9px] ${
            isDark ? "border-white/10 text-slate-300" : "border-black/10 text-slate-600"
          }`}
        >
          → {d.attach_to}
        </div>
      ) : null}
    </div>
  );
};

export default AwsAnnotationNode;

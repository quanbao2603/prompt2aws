import React, { useContext, useState } from "react";
import { NodeResizer, type NodeProps } from "@xyflow/react";

import type { AwsAnnotationNodeData } from "../../canvas/viewModel";
import { CanvasAnnotationResizeContext, CanvasInlineRenameContext, CanvasThemeContext, memoPropsEqual } from "./canvasContext";

const AwsAnnotationNodeInner: React.FC<NodeProps> = ({ id, data, selected }) => {
  const d = data as AwsAnnotationNodeData;
  const { resolvedTheme } = useContext(CanvasThemeContext);
  const inlineRename = useContext(CanvasInlineRenameContext);
  const onResizeAnnotation = useContext(CanvasAnnotationResizeContext);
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
    d.kind === "legend" ? "p2a-panel"
      : d.kind === "callout" ? "p2a-inf border-l-4"
      : isDark ? "p2a-b-aws bg-amber-950 text-slate-100" : "p2a-btn-accent p2a-txt";

  return (
    <div
      data-testid={`annotation-node-${id}`}
      data-annotation-kind={d.kind}
      onDoubleClick={startEdit}
      className={`relative flex h-full w-full cursor-grab flex-col overflow-hidden rounded border p2a-sh active:cursor-grabbing ${kindCls} ${selected ? "p2a-ring outline-amber-500" : ""}`}
    >
      <NodeResizer
        isVisible={Boolean(selected && onResizeAnnotation)}
        minWidth={120}
        minHeight={60}
        lineClassName="border p2a-b-aws"
        handleClassName="h-2 w-2 rounded-full border p2a-b-aws bg-white"
        onResizeEnd={(_ev, params) => {
          onResizeAnnotation?.(id, params.x, params.y, params.width, params.height);
        }}
      />
      {d.kind === "note" ? (
        <span aria-hidden="true" className="p2a-btn-accent pointer-events-none absolute top-0 right-0 h-2.5 w-2.5 border-b border-l" />
      ) : null}

      {d.kind === "legend" ? (
        <div className="border-b p2a-bdr p2a-bg-s px-2 py-0.5 text-[9px] font-bold tracking-wider uppercase p2a-sub">
          LEGEND
        </div>
      ) : d.kind === "callout" ? (
        <div className="px-2 pt-1 text-[9px] font-bold tracking-wider uppercase">CALLOUT</div>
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
            className="nodrag nowheel p2a-b-aws h-full w-full resize-none rounded border bg-transparent p-0.5 text-[10px] leading-snug focus:outline-none"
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
          title={d.attach_to}
          className={`truncate border-t px-2 py-0.5 text-[9px] ${
            "p2a-bdr p2a-sub"
          }`}
        >
          → {d.attachLabel || d.attach_to}
        </div>
      ) : null}
    </div>
  );
};

export const AwsAnnotationNode = React.memo(AwsAnnotationNodeInner, memoPropsEqual);

export default AwsAnnotationNode;

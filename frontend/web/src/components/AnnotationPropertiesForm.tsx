import React, { useEffect, useRef, useState } from "react";

import type {
  AnnotationKind,
  TopologyAnnotation,
  TopologyContainer,
  TopologyEdge,
  TopologyNode
} from "../api/types";

export interface AnnotationPropertiesFormProps {
  annotation: TopologyAnnotation;
  containers: readonly TopologyContainer[];
  nodes: readonly TopologyNode[];
  edges: readonly TopologyEdge[];
  busy: boolean;
  onUpdateAnnotation: (
    annotationId: string,
    changes: {
      kind?: AnnotationKind;
      text?: string;
      attach_to?: string | null;
      parent?: string | null;
    }
  ) => void;
  onDeleteAnnotation: (annotationId: string) => void;
}

export const AWS_LEGEND_PRESET_TEXT =
  "LEGEND\nVPC / Subnet: Network Boundary\nSolid Line: Sync HTTPS / API\nDashed Line: Async Event / Queue\nRed Border: Security / WAF Control";

export const AnnotationPropertiesForm: React.FC<AnnotationPropertiesFormProps> = ({
  annotation,
  containers,
  nodes,
  edges,
  busy,
  onUpdateAnnotation,
  onDeleteAnnotation
}) => {
  const [text, setText] = useState(annotation.text);
  const committedTextRef = useRef<{ id: string; text: string }>({
    id: annotation.id,
    text: annotation.text
  });

  useEffect(() => {
    setText(annotation.text);
    committedTextRef.current = { id: annotation.id, text: annotation.text };
  }, [annotation]);

  const commitText = () => {
    const trimmed = text.trim();
    if (!trimmed || trimmed === committedTextRef.current.text) return;
    committedTextRef.current = { id: annotation.id, text: trimmed };
    onUpdateAnnotation(annotation.id, { text: trimmed });
  };

  const lblCls = "p2a-lbl";
  const inpCls = "p2a-input w-full rounded border px-2 py-1 text-xs";

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        commitText();
      }}
      className="p2a-s2"
    >
      <div>
        <label className={lblCls} htmlFor={`ann-kind-${annotation.id}`}>
          Kind
        </label>
        <select
          id={`ann-kind-${annotation.id}`}
          aria-label="Kind"
          data-testid="annotation-kind-select"
          value={annotation.kind}
          disabled={busy}
          onChange={(e) =>
            onUpdateAnnotation(annotation.id, { kind: e.target.value as AnnotationKind })
          }
          className={inpCls}
        >
          <option value="note" className="p2a-option">
            Sticky Note
          </option>
          <option value="callout" className="p2a-option">
            Callout
          </option>
          <option value="legend" className="p2a-option">
            Legend Box
          </option>
        </select>
      </div>

      <div>
        <div className="mb-1 flex items-center justify-between gap-2">
          <label className="p2a-lbl mb-0" htmlFor={`ann-text-${annotation.id}`}>
            Text (multi-line)
          </label>
          <button
            type="button"
            data-testid="annotation-legend-preset-btn"
            disabled={busy}
            onClick={() => {
              setText(AWS_LEGEND_PRESET_TEXT);
              committedTextRef.current = { id: annotation.id, text: AWS_LEGEND_PRESET_TEXT };
              onUpdateAnnotation(annotation.id, {
                kind: "legend",
                text: AWS_LEGEND_PRESET_TEXT
              });
            }}
            className="p2a-cbtn py-0.5 p2a-xs"
          >
            AWS Legend Preset
          </button>
        </div>
        <textarea
          id={`ann-text-${annotation.id}`}
          aria-label="Annotation text"
          data-testid="annotation-text-input"
          rows={5}
          value={text}
          disabled={busy}
          onChange={(e) => setText(e.target.value)}
          onBlur={commitText}
          placeholder="Add architecture notes, callout text, or multi-line legend..."
          className={inpCls}
        />
      </div>

      <div>
        <label className={lblCls} htmlFor={`ann-attach-${annotation.id}`}>
          Attach To
        </label>
        <select
          id={`ann-attach-${annotation.id}`}
          aria-label="Attach To"
          data-testid="annotation-attach-select"
          value={annotation.attach_to ?? ""}
          disabled={busy}
          onChange={(e) =>
            onUpdateAnnotation(annotation.id, {
              attach_to: e.target.value ? e.target.value : null
            })
          }
          className={inpCls}
        >
          <option value="" className="p2a-option">
            (None)
          </option>
          {nodes.map((n) => (
            <option key={`n-${n.id}`} value={n.id} className="p2a-option">
              Node: {n.label} ({n.id})
            </option>
          ))}
          {containers.map((c) => (
            <option key={`c-${c.id}`} value={c.id} className="p2a-option">
              Container: {c.label} ({c.id})
            </option>
          ))}
          {edges.map((ed) => (
            <option key={`e-${ed.id}`} value={ed.id} className="p2a-option">
              Edge: {ed.label?.trim() || `${ed.from} → ${ed.to}`} ({ed.id})
            </option>
          ))}
        </select>
      </div>

      <div>
        <label className={lblCls} htmlFor={`ann-parent-${annotation.id}`}>
          Parent Container
        </label>
        <select
          id={`ann-parent-${annotation.id}`}
          aria-label="Parent Container"
          data-testid="annotation-parent-select"
          value={annotation.parent ?? ""}
          disabled={busy}
          onChange={(e) =>
            onUpdateAnnotation(annotation.id, {
              parent: e.target.value ? e.target.value : null
            })
          }
          className={inpCls}
        >
          <option value="" className="p2a-option">
            (Top-level)
          </option>
          {containers.map((c) => (
            <option key={c.id} value={c.id} className="p2a-option">
              {c.label} ({c.kind})
            </option>
          ))}
        </select>
      </div>

      <div className="flex flex-wrap items-center gap-1.5 pt-1">
        <button type="submit" disabled={busy || !text.trim()} className="p2a-btn-navy p2a-sm">
          Save
        </button>
        <button
          type="button"
          data-testid="annotation-delete-btn"
          disabled={busy}
          onClick={() => onDeleteAnnotation(annotation.id)}
          className="p2a-btn-danger ml-auto rounded border px-2 py-1 p2a-sm font-medium disabled:opacity-40"
        >
          Delete
        </button>
      </div>
    </form>
  );
};

export default AnnotationPropertiesForm;

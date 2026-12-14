import React, { useRef } from "react";

import type { AnnotationKind } from "../../api/types";
import { useOutsideClick } from "../../hooks/useOutsideClick";

interface AnnotationAddMenuProps {
  onPick: (kind: AnnotationKind) => void;
  onClose: () => void;
}

const ITEMS: ReadonlyArray<{ kind: AnnotationKind; label: string; hint: string }> = [
  { kind: "note", label: "Sticky Note", hint: "Freeform reminder" },
  { kind: "callout", label: "Callout", hint: "Highlight design decision" },
  { kind: "legend", label: "Legend Box", hint: "Key / color reference" }
];

export const AnnotationAddMenu: React.FC<AnnotationAddMenuProps> = ({ onPick, onClose }) => {
  const ref = useRef<HTMLDivElement | null>(null);
  useOutsideClick(ref, true, onClose, onClose);

  return (
    <div
      ref={ref}
      role="menu"
      aria-label="Add annotation menu"
      data-testid="annotation-add-menu"
      style={{ transform: "translateY(-50%)" }}
      className="p2a-panel p2a-sh absolute top-1/2 left-full z-40 ml-2 w-44 rounded-lg border py-1"
    >
      <div className="p2a-sec-hdr px-3 pt-1 pb-0.5">Add Annotation</div>
      {ITEMS.map((item) => (
        <button
          key={item.kind}
          type="button"
          data-testid={`add-annotation-${item.kind}`}
          onClick={() => onPick(item.kind)}
          className="p2a-mitem flex-col items-start gap-0"
        >
          <span className="font-medium">{item.label}</span>
          <span className="p2a-xs p2a-muted">{item.hint}</span>
        </button>
      ))}
    </div>
  );
};

export default AnnotationAddMenu;

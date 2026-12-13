import React from "react";

import type { ArchitecturePage } from "../api/types";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";
import { IcoChevron, IcoLayers, IcoNote } from "./SvgIcon";

interface OutlinePanelProps {
  page: ArchitecturePage | null;
  selected: SelectedElement | null;
  onSelect: (sel: SelectedElement) => void;
}

const rowCls = (active: boolean) =>
  `flex w-full items-center justify-between rounded px-2 py-1 text-left ${
    active ? "p2a-acc font-semibold p2a-txt" : "p2a-sub p2a-hov"
  }`;

const hdrCls = "p2a-sec-hdr mb-1 flex items-center gap-1";

export const OutlinePanel: React.FC<OutlinePanelProps> = ({ page, selected, onSelect }) => {
  if (!page) {
    return (
      <div className="flex-1 overflow-y-auto p-2 text-xs">
        <p className="p-3 text-center p2a-muted">No active architecture document.</p>
      </div>
    );
  }
  const containers = page.topology?.containers ?? [];
  const nodes = page.topology?.nodes ?? [];
  const edges = page.topology?.edges ?? [];
  const annotations = page.topology?.annotations ?? [];

  const sections = [
    ["Containers", IcoLayers, containers.map((c) => [c.id, "container", c.label, c.kind, undefined] as const)],
    ["Services", IcoLayers, nodes.map((n) => [n.id, "node", n.label, n.catalog_ref?.slug ?? n.kind, undefined] as const)],
    ["Edges", IcoChevron, edges.map((e) => [e.id, "edge", e.label || `${e.from} → ${e.to}`, e.relation ?? e.direction ?? "one_way", `outline-edge-${e.id}`] as const)],
    ["Annotations", IcoNote, annotations.map((a) => [a.id, "annotation", a.text.split("\n")[0] || a.id, a.kind, `outline-annotation-${a.id}`] as const)]
  ] as const;

  return (
    <div className="flex-1 overflow-y-auto p-2 text-xs">
      <div className="p2a-s3">
        {sections.map(([title, Icon, items]) => (
          <div key={title}>
            <div className={hdrCls}>
              <Icon className={`h-3 w-3 ${title === "Edges" ? "-rotate-90" : ""}`} /> {title} ({items.length})
            </div>
            <div className="p2a-s1">
              {items.map(([id, type, label, meta, tid]) => (
                <button
                  key={id}
                  type="button"
                  data-testid={tid}
                  onClick={() => onSelect({ type, id })}
                  className={rowCls(selected?.id === id && selected?.type === type)}
                >
                  <span className="truncate">{label}</span>
                  <span className={`ml-1 shrink-0 p2a-xs p2a-muted ${type !== "container" ? "font-mono" : ""}`}>{meta}</span>
                </button>
              ))}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
};

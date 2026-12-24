import React, { useMemo, useState } from "react";

import type { ArchitecturePage, LayoutResult, TopologyContainer, TopologyNode } from "../../api/types";
import type { SelectedElement } from "../canvas/ArchitectureCanvas";
import { IcoChevron, IcoLayers, IcoNote, IcoSearch, IcoServer } from "../SvgIcon";

interface OutlinePanelProps {
  page: ArchitecturePage | null;
  layout?: LayoutResult | null;
  selected: SelectedElement | null;
  onSelect: (sel: SelectedElement) => void;
  onFocusPoint?: (x: number, y: number) => void;
}

const resolveCenter = (layout: LayoutResult | null | undefined, type: SelectedElement["type"], id: string) => {
  if (!layout) return null;
  const r = type === "container" ? layout.containers?.[id]?.outer_rect : type === "node" ? layout.nodes?.[id]?.body_rect : type === "annotation" ? layout.annotations?.[id]?.rect : layout.edges?.[id]?.label_rect;
  if (r) return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  const pts = type === "edge" ? layout.edges?.[id]?.points : undefined;
  return pts?.length ? pts[Math.floor(pts.length / 2)] : null;
};

const Item: React.FC<{
  testId: string;
  active: boolean;
  label: string;
  meta: string;
  mono?: boolean;
  pad?: number;
  Icon?: React.FC<{ className?: string }>;
  onClick: () => void;
}> = ({ testId, active, label, meta, mono, pad, Icon, onClick }) => (
  <button type="button" data-testid={testId} style={pad ? { paddingLeft: pad } : undefined} onClick={onClick} className={`flex w-full items-center justify-between rounded px-2 py-1 text-left ${active ? "p2a-acc font-semibold p2a-txt" : "p2a-sub p2a-hov"}`}>
    <span className="flex min-w-0 items-center gap-1 truncate">
      {Icon ? <Icon className="h-3 w-3 shrink-0 p2a-muted" /> : null}
      <span className="truncate">{label}</span>
    </span>
    <span className={`ml-1 shrink-0 p2a-xs p2a-muted ${mono ? "font-mono" : ""}`}>{meta}</span>
  </button>
);

export const OutlinePanel: React.FC<OutlinePanelProps> = ({ page, layout, selected, onSelect, onFocusPoint }) => {
  const [query, setQuery] = useState("");
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const containers = page?.topology?.containers ?? [];
  const nodes = page?.topology?.nodes ?? [];
  const edges = page?.topology?.edges ?? [];
  const annotations = page?.topology?.annotations ?? [];
  const q = query.trim().toLowerCase();

  const tree = useMemo(() => {
    const cIds = new Set(containers.map((c) => c.id));
    const cc = new Map<string, TopologyContainer[]>(), cn = new Map<string, TopologyNode[]>();
    const rc: TopologyContainer[] = [], rn: TopologyNode[] = [];
    const push = <T,>(m: Map<string, T[]>, k: string, v: T) => m.set(k, [...(m.get(k) ?? []), v]);
    for (const c of containers) if (c.parent && cIds.has(c.parent)) push(cc, c.parent, c); else rc.push(c);
    for (const n of nodes) if (n.parent && cIds.has(n.parent)) push(cn, n.parent, n); else rn.push(n);
    return { cc, cn, rc, rn };
  }, [containers, nodes]);

  if (!page) return <div className="flex-1 p-3 text-center text-xs p2a-muted">No active document.</div>;

  const pick = (type: SelectedElement["type"], id: string) => {
    onSelect({ type, id });
    const pt = resolveCenter(layout, type, id);
    if (pt) onFocusPoint?.(pt.x, pt.y);
  };
  const hit = (...parts: Array<string | null | undefined>) => !q || parts.filter(Boolean).join(" ").toLowerCase().includes(q);
  const hasDescHit = (cid: string): boolean =>
    (tree.cn.get(cid) ?? []).some((n) => hit(n.label, n.id, n.catalog_ref?.slug)) ||
    (tree.cc.get(cid) ?? []).some((c) => hit(c.label, c.id, c.kind) || hasDescHit(c.id));

  const renderNode = (n: TopologyNode, pad?: number) => (
    <Item key={n.id} testId={`outline-node-${n.id}`} active={selected?.id === n.id && selected?.type === "node"} label={n.label} meta={n.catalog_ref?.slug ?? n.kind} mono pad={pad} Icon={IcoServer} onClick={() => pick("node", n.id)} />
  );

  const renderBranch = (c: TopologyContainer, depth: number): React.ReactNode => {
    const kidsC = tree.cc.get(c.id) ?? [], kidsN = tree.cn.get(c.id) ?? [];
    const selfHit = hit(c.label, c.id, c.kind, c.subtitle);
    if (q && !selfHit && !hasDescHit(c.id)) return null;
    const isOpen = q ? true : !collapsed[c.id];
    return (
      <div key={c.id} style={{ paddingLeft: depth * 10 }}>
        <div className="flex items-center">
          {kidsC.length || kidsN.length ? (
            <button type="button" aria-label={`Toggle ${c.label}`} onClick={() => setCollapsed((p) => ({ ...p, [c.id]: !p[c.id] }))} className="mr-0.5 rounded p-0.5 p2a-muted p2a-hov">
              <IcoChevron className="h-3 w-3" style={isOpen ? undefined : { transform: "rotate(-90deg)" }} />
            </button>
          ) : <span className="mr-0.5 w-4 shrink-0" />}
          <Item testId={`outline-container-${c.id}`} active={selected?.id === c.id && selected?.type === "container"} label={c.label} meta={c.kind} Icon={IcoLayers} onClick={() => pick("container", c.id)} />
        </div>
        {isOpen ? (
          <div className="p2a-s1 mt-0.5">
            {kidsC.map((ch) => renderBranch(ch, depth + 1))}
            {kidsN.filter((n) => selfHit || hit(n.label, n.id, n.catalog_ref?.slug)).map((n) => renderNode(n, (depth + 1) * 10 + 18))}
          </div>
        ) : null}
      </div>
    );
  };

  const fEdges = edges.filter((e) => hit(e.label, e.from, e.to, e.id, e.relation));
  const fAnns = annotations.filter((a) => hit(a.text, a.id, a.kind));

  return (
    <div className="flex min-h-0 flex-1 flex-col text-xs">
      <div className="border-b p2a-bdr-s p-2">
        <div className="relative">
          <IcoSearch className="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 p2a-muted" />
          <input type="text" aria-label="Filter outline" data-testid="outline-search-input" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter hierarchy..." className="p2a-input w-full rounded-md border py-1.5 pr-2 pl-8 text-xs" />
        </div>
      </div>
      <div className="p2a-s3 flex-1 overflow-y-auto p-2">
        <div>
          <div className="p2a-sec-hdr mb-1 flex items-center gap-1"><IcoLayers className="h-3 w-3" /> Hierarchy ({containers.length + nodes.length})</div>
          <div className="p2a-s1">
            {tree.rc.map((c) => renderBranch(c, 0))}
            {tree.rn.filter((n) => hit(n.label, n.id, n.catalog_ref?.slug)).map((n) => renderNode(n))}
          </div>
        </div>
        {fEdges.length ? (
          <div>
            <div className="p2a-sec-hdr mb-1 flex items-center gap-1"><IcoChevron className="h-3 w-3" style={{ transform: "rotate(-90deg)" }} /> Edges ({fEdges.length})</div>
            <div className="p2a-s1">{fEdges.map((e) => <Item key={e.id} testId={`outline-edge-${e.id}`} active={selected?.id === e.id && selected?.type === "edge"} label={e.label || `${e.from} → ${e.to}`} meta={e.relation ?? e.direction ?? "one_way"} mono onClick={() => pick("edge", e.id)} />)}</div>
          </div>
        ) : null}
        {fAnns.length ? (
          <div>
            <div className="p2a-sec-hdr mb-1 flex items-center gap-1"><IcoNote className="h-3 w-3" /> Annotations ({fAnns.length})</div>
            <div className="p2a-s1">{fAnns.map((a) => <Item key={a.id} testId={`outline-annotation-${a.id}`} active={selected?.id === a.id && selected?.type === "annotation"} label={a.text.split("\n")[0] || a.id} meta={a.kind} mono onClick={() => pick("annotation", a.id)} />)}</div>
          </div>
        ) : null}
      </div>
    </div>
  );
};

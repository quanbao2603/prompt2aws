import type {
  ArchitecturePage,
  IntRect,
  LayoutResult,
  TopologyContainer,
  TopologyEdge,
  TopologyNode
} from "../api/types";

export interface CanvasClipboardSnapshot {
  containers: Array<{ container: TopologyContainer; rect: IntRect | null }>;
  nodes: Array<{ node: TopologyNode; rect: IntRect | null }>;
  edges: TopologyEdge[];
}

function deepClone<T>(value: T): T {
  if (typeof structuredClone === "function") return structuredClone(value);
  return JSON.parse(JSON.stringify(value)) as T;
}

/** Captures selected containers, nodes, and internal connecting edges into a RAM-only snapshot. */
export function captureClipboardSnapshot(
  selectedIds: ReadonlySet<string>,
  page: ArchitecturePage | null,
  layout: LayoutResult | null
): CanvasClipboardSnapshot | null {
  if (!page || selectedIds.size === 0) return null;

  const containers = (page.topology?.containers ?? [])
    .filter((c) => selectedIds.has(c.id))
    .map((container) => ({
      container: deepClone(container),
      rect: layout?.containers?.[container.id]?.outer_rect ? { ...layout.containers[container.id].outer_rect } : null
    }));

  const nodes = (page.topology?.nodes ?? [])
    .filter((n) => selectedIds.has(n.id))
    .map((node) => ({
      node: deepClone(node),
      rect: layout?.nodes?.[node.id]?.body_rect ? { ...layout.nodes[node.id].body_rect } : null
    }));

  if (containers.length === 0 && nodes.length === 0) return null;

  const copiedIds = new Set<string>([
    ...containers.map((c) => c.container.id),
    ...nodes.map((n) => n.node.id)
  ]);
  const edges = (page.topology?.edges ?? [])
    .filter((e) => copiedIds.has(e.from) && copiedIds.has(e.to))
    .map((e) => deepClone(e));

  return { containers, nodes, edges };
}

/** Dispatches Ctrl/Cmd + C / V / D shortcuts when canvas has focus outside form inputs. */
export function dispatchCanvasClipboardShortcut(
  e: KeyboardEvent,
  selectedIds: readonly string[],
  handlers: {
    onCopy?: (ids: string[]) => void;
    onPaste?: () => void;
    onDuplicate?: (ids: string[]) => void;
  }
): void {
  const target = e.target as HTMLElement | null;
  if (
    target &&
    (target.tagName === "INPUT" ||
      target.tagName === "TEXTAREA" ||
      target.tagName === "SELECT" ||
      target.isContentEditable)
  ) {
    return;
  }
  if (!(e.ctrlKey || e.metaKey)) return;
  const key = e.key.toLowerCase();
  if (key === "c" && selectedIds.length > 0 && handlers.onCopy) {
    e.preventDefault();
    handlers.onCopy([...selectedIds]);
  } else if (key === "v" && handlers.onPaste) {
    e.preventDefault();
    handlers.onPaste();
  } else if (key === "d" && selectedIds.length > 0 && handlers.onDuplicate) {
    e.preventDefault();
    handlers.onDuplicate([...selectedIds]);
  }
}

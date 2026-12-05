/**
 * Rust `p2a-layout` geometry & canonical `LayoutPatch` / `TopologyPatch` DTOs.
 */

export interface IntRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface IntPoint {
  x: number;
  y: number;
}

export interface ContainerGeometry {
  outer_rect: IntRect;
  header_rect: IntRect;
  content_rect: IntRect;
  pinned?: boolean;
}

export interface NodeGeometry {
  body_rect: IntRect;
  label_rect: IntRect;
  label_lines: string[];
  pinned?: boolean;
}

export interface EdgeRoute {
  points: IntPoint[];
  label_rect?: IntRect | null;
}

export interface LayoutResult {
  page_id: string;
  bounds: IntRect;
  topology_fingerprint: string;
  full_fingerprint: string;
  containers: Record<string, ContainerGeometry>;
  nodes: Record<string, NodeGeometry>;
  edges: Record<string, EdgeRoute>;
}

export interface LayoutOverrides {
  containers?: Record<
    string,
    {
      x?: number;
      y?: number;
      w?: number;
      h?: number;
      pinned?: boolean;
      locked?: boolean;
      collapsed?: boolean;
      position?: { x: number; y: number };
      size?: { w: number; h: number };
    }
  >;
  nodes?: Record<
    string,
    {
      x?: number;
      y?: number;
      w?: number;
      h?: number;
      pinned?: boolean;
      position?: { x: number; y: number };
      size?: { w: number; h: number };
    }
  >;
  edges?: Record<string, unknown>;
}

export interface LayoutOperationPayload {
  op: "pin_node" | "unpin_node" | "pin_container" | "unpin_container";
  id: string;
  position?: { x: number; y: number };
  size?: { w: number; h: number };
}

export interface LayoutPatchRequestPayload {
  expected_document_revision: number;
  patch: {
    patch_kind: "layout";
    patch_version: 1;
    target_page_id: string;
    base_full_fingerprint: string;
    source: { actor: "canvas"; request_id: string };
    operations: LayoutOperationPayload[];
  };
}

export type PinNodePatchPayload = LayoutPatchRequestPayload;

export type TopologyOperationPayload =
  | {
      op: "add_container";
      container: {
        id: string;
        kind: string;
        label: string;
        subtitle?: string;
        parent?: string;
      };
    }
  | {
      op: "add_node";
      node: {
        id: string;
        kind: string;
        label: string;
        subtitle?: string;
        parent?: string;
        catalog_ref?: {
          catalog_id: string;
          entry_id: string;
          kind: string;
          slug: string;
          asset?: string;
        };
        icon_ref?: { asset?: string; slug?: string };
      };
    }
  | {
      op: "update_node";
      id: string;
      changes: {
        label?: string;
        subtitle?: string | null;
        parent?: string | null;
      };
    }
  | {
      op: "move_node_parent";
      id: string;
      parent: string | null;
    }
  | {
      op: "delete_node";
      id: string;
      cascade?: boolean;
    }
  | {
      op: "update_container";
      id: string;
      changes: {
        label?: string;
        subtitle?: string | null;
        parent?: string | null;
      };
    }
  | {
      op: "delete_container";
      id: string;
      cascade?: boolean;
    }
  | {
      op: "add_edge";
      edge: {
        id: string;
        from: string;
        to: string;
        label?: string;
        direction?: "one_way" | "bidirectional" | "none";
      };
    }
  | {
      op: "delete_edge";
      id: string;
    };

export interface TopologyPatchRequestPayload {
  expected_document_revision: number;
  patch: {
    patch_kind: "topology";
    patch_version: 1;
    target_page_id: string;
    base_topology_fingerprint: string;
    summary: string;
    source: { actor: "canvas"; request_id: string };
    operations: TopologyOperationPayload[];
  };
}

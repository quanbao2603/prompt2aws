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
  icon_rect?: IntRect | null;
  title_rect?: IntRect;
  content_rect: IntRect;
  collapsed?: boolean;
  pinned?: boolean;
}

export interface NodeGeometry {
  body_rect: IntRect;
  label_rect: IntRect;
  label_lines: string[];
  subtitle_lines?: string[];
  label_position?: "bottom" | "top" | "right" | "left";
  pinned?: boolean;
}

export type EdgeRoutingStyleValue = "orthogonal" | "smooth_step" | "bezier" | "straight";

export interface EdgeRoute {
  points: IntPoint[];
  routing_style?: EdgeRoutingStyleValue | null;
  label_rect?: IntRect | null;
  label_lines?: string[];
  label_truncated?: boolean;
  color?: string | null;
}

export interface AnnotationGeometry {
  id: string;
  kind?: "note" | "callout" | "legend";
  parent?: string | null;
  attach_to?: string | null;
  rect: IntRect;
  lines: string[];
  pinned: boolean;
}

export interface LayoutResult {
  page_id: string;
  bounds: IntRect;
  topology_fingerprint: string;
  full_fingerprint: string;
  containers: Record<string, ContainerGeometry>;
  nodes: Record<string, NodeGeometry>;
  edges: Record<string, EdgeRoute>;
  annotations?: Record<string, AnnotationGeometry>;
}

export interface PortAnchor {
  side: "top" | "right" | "bottom" | "left";
  offset: number;
}

export interface EdgeLayoutOverride {
  source_port?: PortAnchor | null;
  target_port?: PortAnchor | null;
  waypoints?: IntPoint[];
  label_offset?: IntPoint | null;
  color?: string | null;
  routing_style?: EdgeRoutingStyleValue | null;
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
  edges?: Record<string, EdgeLayoutOverride>;
  annotations?: Record<
    string,
    {
      x?: number;
      y?: number;
      w?: number;
      h?: number;
      pinned?: boolean;
      layer_id?: string | null;
    }
  >;
}

export type LayoutOperationPayload =
  | {
      op: "pin_node" | "unpin_node" | "pin_container" | "unpin_container";
      id: string;
      position?: { x: number; y: number };
      size?: { w: number; h: number };
    }
  | {
      op: "pin_annotation";
      id: string;
      position: { x: number; y: number };
      size?: { w: number; h: number };
      layer_id?: string;
    }
  | {
      op: "set_edge_route";
      id: string;
      source_port?: PortAnchor | null;
      target_port?: PortAnchor | null;
      waypoints?: Array<{ x: number; y: number }>;
      label_offset?: { x: number; y: number } | null;
      color?: string | null;
      routing_style?: EdgeRoutingStyleValue | null;
      clear_routing_style?: boolean;
    };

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

export type EdgeDirectionValue = "one_way" | "bidirectional" | "none";
export type EdgeRelationValue =
  | "traffic"
  | "data_read"
  | "data_write"
  | "event_trigger"
  | "deploy"
  | "monitoring"
  | "auth";

export interface EdgeSemanticStylePayload {
  dashed?: boolean;
  animated?: boolean;
  emphasis?: "normal" | "primary" | "muted";
}

export interface EdgeSimActionPayload {
  action_type: "read" | "write" | "trigger";
  query?: string | null;
  payload_template?: string | null;
}

export interface EdgeChangesPayload {
  from?: string;
  to?: string;
  label?: string | null;
  description?: string | null;
  direction?: EdgeDirectionValue;
  relation?: EdgeRelationValue | null;
  style?: EdgeSemanticStylePayload | null;
  iac_dependency?: boolean | null;
  simulation_action?: EdgeSimActionPayload | null;
}

export type TopologyOperationPayload =
  | {
      op: "add_container";
      container: {
        id: string;
        kind: string;
        label: string;
        subtitle?: string | null;
        parent?: string | null;
        icon_ref?: { asset?: string | null; slug?: string | null } | null;
        border_style?: string | null;
        metadata?: Record<string, unknown>;
      };
    }
  | {
      op: "add_node";
      node: {
        id: string;
        kind: string;
        label: string;
        subtitle?: string | null;
        parent?: string | null;
        catalog_ref?: {
          catalog_id?: string;
          entry_id?: string | null;
          kind?: string | null;
          slug: string;
          asset?: string | null;
          category?: string | null;
        } | null;
        icon_ref?: { asset?: string | null; slug?: string | null } | null;
        metadata?: Record<string, unknown>;
      };
    }
  | {
      op: "update_node";
      id: string;
      changes: {
        label?: string;
        subtitle?: string | null;
        parent?: string | null;
        metadata?: Record<string, unknown>;
        iac?: { resource_type?: string | null; resource_name?: string | null; custom_args?: Record<string, unknown> } | null;
        aws_ref?: {
          arn?: string | null;
          resource_id?: string | null;
          region?: string | null;
          source: "manual" | "aws_discovery" | "ministack";
        } | null;
        pricing?: { region?: string; sku?: string; quantity?: number } | null;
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
        metadata?: Record<string, unknown>;
        iac?: { resource_type?: string | null; resource_name?: string | null; custom_args?: Record<string, unknown> } | null;
        aws_ref?: {
          arn?: string | null;
          resource_id?: string | null;
          region?: string | null;
          source: "manual" | "aws_discovery" | "ministack";
        } | null;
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
        label?: string | null;
        description?: string | null;
        direction?: EdgeDirectionValue | string;
        relation?: EdgeRelationValue | string | null;
        style?: EdgeSemanticStylePayload | null;
        iac_dependency?: boolean | null;
        simulation_action?: EdgeSimActionPayload | null;
      };
    }
  | {
      op: "update_edge";
      id: string;
      changes: EdgeChangesPayload;
    }
  | {
      op: "delete_edge";
      id: string;
    }
  | {
      op: "add_annotation";
      annotation: {
        id: string;
        kind: "note" | "callout" | "legend";
        text: string;
        attach_to?: string | null;
        parent?: string | null;
      };
    }
  | {
      op: "update_annotation";
      id: string;
      changes: {
        kind?: "note" | "callout" | "legend";
        text?: string;
        attach_to?: string | null;
        parent?: string | null;
      };
    }
  | {
      op: "delete_annotation";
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

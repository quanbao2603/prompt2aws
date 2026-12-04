import React, { createContext, useContext, useEffect, useRef, useState } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  getSmoothStepPath,
  Handle,
  NodeResizer,
  Position,
  useConnection,
  useInternalNode,
  type EdgeProps,
  type NodeProps
} from "@xyflow/react";
import { AlertTriangle, Cloud, Layers, Lock, Network, Plus, Server, Shield } from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type { ThemePreset } from "../api/types";
import {
  computeSmartEdgeRoute,
  type AwsContainerNodeData,
  type AwsServiceNodeData,
  type EdgeSide,
  type OrthogonalRustEdgeData,
  type QuickConnectDirection
} from "../canvas/layoutAdapter";

let cachedDescLookup: ((slug: string, label: string) => string) | null = null;
let descLookupPromise: Promise<(slug: string, label: string) => string> | null = null;

function loadAwsServiceDescriptionLookup(): Promise<(slug: string, label: string) => string> {
  if (cachedDescLookup) return Promise.resolve(cachedDescLookup);
  if (!descLookupPromise) {
    descLookupPromise = import("../canvas/awsServiceInfo").then((m) => {
      cachedDescLookup = m.getAwsServiceDescription;
      return m.getAwsServiceDescription;
    });
  }
  return descLookupPromise;
}

export const CanvasApiContext = createContext<LocalCanvasApiClient | null>(null);
export const CanvasThemeContext = createContext<ThemePreset>("system");
export const CanvasResizeContext = createContext<
  ((id: string, x: number, y: number, w: number, h: number) => void) | null
>(null);
export const CanvasQuickConnectContext = createContext<{
  activeNodeId: string | null;
  openPicker: (sourceNodeId: string, direction: QuickConnectDirection, anchorRect: DOMRect) => void;
} | null>(null);

interface ContainerStyleSpec {
  border: string;
  bg: string;
  headerBg: string;
  headerText: string;
  badgeBg: string;
  badge: string;
  minimalHeader?: boolean;
}

function getContainerStyle(kind: string, isDark: boolean): ContainerStyleSpec {
  const k = kind.toLowerCase();
  if (k.includes("aws_cloud") || k === "cloud") {
    return isDark
      ? {
          border: "border-slate-400/60 border-2 border-solid",
          bg: "bg-[#0f1f38]/65",
          headerBg: "bg-[#1a2d4a]/95 border-b border-slate-400/30",
          headerText: "text-slate-100",
          badgeBg: "bg-white/15",
          badge: "AWS Cloud"
        }
      : {
          border: "border-[#232F3E] border-2 border-solid",
          bg: "bg-white/95",
          headerBg: "bg-[#232F3E]",
          headerText: "text-white",
          badgeBg: "bg-white/15",
          badge: "AWS Cloud"
        };
  }
  if (k.includes("region")) {
    return isDark
      ? {
          border: "border-[#22D3EE]/70 border-2 border-dashed",
          bg: "bg-[#083344]/35",
          headerBg: "bg-[#00A4A6]/25 border-b border-[#22D3EE]/25",
          headerText: "text-cyan-200",
          badgeBg: "bg-white/10",
          badge: "Region"
        }
      : {
          border: "border-[#00A4A6] border-2 border-dashed",
          bg: "bg-[#E6F6F7]/30",
          headerBg: "bg-[#00A4A6]/15",
          headerText: "text-[#006B6D]",
          badgeBg: "bg-black/10",
          badge: "Region"
        };
  }
  if (k.includes("vpc")) {
    return isDark
      ? {
          border: "border-[#34D399]/75 border-2 border-solid",
          bg: "bg-[#052e16]/40",
          headerBg: "bg-[#166534]/40 border-b border-[#34D399]/25",
          headerText: "text-emerald-200",
          badgeBg: "bg-white/10",
          badge: "VPC"
        }
      : {
          border: "border-[#248814] border-2 border-solid",
          bg: "bg-white/90",
          headerBg: "bg-[#248814]/12",
          headerText: "text-[#1E6E10]",
          badgeBg: "bg-black/10",
          badge: "VPC"
        };
  }
  if (k.includes("public_subnet")) {
    return isDark
      ? {
          border: "border-[#84CC16]/75 border border-solid",
          bg: "bg-[#1a2e05]/45",
          headerBg: "bg-[#3f6212]/40 border-b border-[#84CC16]/25",
          headerText: "text-lime-200",
          badgeBg: "bg-white/10",
          badge: "Public Subnet"
        }
      : {
          border: "border-[#248814] border border-solid",
          bg: "bg-[#F2F8F0]/75",
          headerBg: "bg-[#248814]/12",
          headerText: "text-[#1E6E10]",
          badgeBg: "bg-black/10",
          badge: "Public Subnet"
        };
  }
  if (k.includes("private_subnet") || k.includes("subnet")) {
    return isDark
      ? {
          border: "border-[#06B6D4]/75 border border-solid",
          bg: "bg-[#083344]/45",
          headerBg: "bg-[#155e75]/40 border-b border-[#06B6D4]/25",
          headerText: "text-cyan-200",
          badgeBg: "bg-white/10",
          badge: "Private Subnet"
        }
      : {
          border: "border-[#00A4A6] border border-solid",
          bg: "bg-[#E6F6F7]/65",
          headerBg: "bg-[#00A4A6]/14",
          headerText: "text-[#006B6D]",
          badgeBg: "bg-black/10",
          badge: "Private Subnet"
        };
  }
  if (k.includes("availability_zone") || k === "az") {
    return isDark
      ? {
          border: "border-[#38BDF8]/70 border border-dashed",
          bg: "bg-[#0c4a6e]/30",
          headerBg: "bg-[#075985]/35 border-b border-[#38BDF8]/25",
          headerText: "text-sky-200",
          badgeBg: "bg-white/10",
          badge: "AZ"
        }
      : {
          border: "border-[#147EBA] border border-dashed",
          bg: "bg-[#EFF8FC]/40",
          headerBg: "bg-[#147EBA]/10",
          headerText: "text-[#147EBA]",
          badgeBg: "bg-black/10",
          badge: "AZ"
        };
  }
  if (k.includes("security_group")) {
    return isDark
      ? {
          border: "border-[#FB7185]/75 border border-dashed",
          bg: "bg-[#4c0519]/35",
          headerBg: "bg-[#881337]/40 border-b border-[#FB7185]/25",
          headerText: "text-rose-200",
          badgeBg: "bg-white/10",
          badge: "Security Group"
        }
      : {
          border: "border-[#DD344C] border border-dashed",
          bg: "bg-[#FDF2F4]/40",
          headerBg: "bg-[#DD344C]/10",
          headerText: "text-[#B51D35]",
          badgeBg: "bg-black/10",
          badge: "Security Group"
        };
  }
  if (k.includes("component_group") || k === "custom" || k === "generic_group") {
    return isDark
      ? {
          border: "border-slate-400/65 border-[1.5px] border-dashed",
          bg: "bg-slate-900/25",
          headerBg: "bg-transparent",
          headerText: "text-slate-200",
          badgeBg: "bg-white/10",
          badge: "Group",
          minimalHeader: true
        }
      : {
          border: "border-slate-400 border-[1.5px] border-dashed",
          bg: "bg-white/40",
          headerBg: "bg-transparent",
          headerText: "text-slate-700",
          badgeBg: "bg-black/10",
          badge: "Group",
          minimalHeader: true
        };
  }
  return isDark
    ? {
        border: "border-slate-400/55 border border-dashed",
        bg: "bg-slate-900/45",
        headerBg: "bg-slate-800/70 border-b border-slate-500/30",
        headerText: "text-slate-200",
        badgeBg: "bg-white/10",
        badge: kind.replace(/_/g, " ")
      }
    : {
        border: "border-[#7D8998] border border-dashed",
        bg: "bg-white/60",
        headerBg: "bg-slate-100/75",
        headerText: "text-slate-700",
        badgeBg: "bg-black/10",
        badge: kind.replace(/_/g, " ")
      };
}

function ContainerIcon({ kind }: { kind: string }) {
  const k = kind.toLowerCase();
  if (k.includes("cloud")) return <Cloud className="h-3.5 w-3.5 shrink-0" />;
  if (k.includes("security")) return <Shield className="h-3.5 w-3.5 shrink-0" />;
  if (k.includes("private")) return <Lock className="h-3.5 w-3.5 shrink-0" />;
  if (k.includes("vpc") || k.includes("subnet")) return <Network className="h-3.5 w-3.5 shrink-0" />;
  return <Layers className="h-3.5 w-3.5 shrink-0" />;
}

export const AwsContainerNode: React.FC<NodeProps> = ({ id, data, selected }) => {
  const d = data as AwsContainerNodeData;
  const canvasTheme = useContext(CanvasThemeContext);
  const isDark = canvasTheme !== "light";
  const spec = getContainerStyle(d.kind, isDark);
  const api = useContext(CanvasApiContext);
  const onResizeContainer = useContext(CanvasResizeContext);
  const [groupIconUrl, setGroupIconUrl] = useState<string | null>(null);

  useEffect(() => {
    let mounted = true;
    if (api && d.iconAsset) {
      void api.fetchIconDataUrl(d.iconAsset).then((url) => {
        if (mounted) setGroupIconUrl(url);
      });
    } else {
      setGroupIconUrl(null);
    }
    return () => {
      mounted = false;
    };
  }, [api, d.iconAsset]);

  const previewRing =
    d.previewStatus === "added"
      ? "ring-2 ring-emerald-400"
      : d.previewStatus === "updated"
        ? "ring-2 ring-amber-400"
        : d.previewStatus === "deleted"
          ? "ring-2 ring-rose-500/70 opacity-50"
          : "";

  return (
    <div
      data-preview-status={d.previewStatus ?? undefined}
      className={`pointer-events-none h-full w-full rounded-sm transition-shadow ${spec.border} ${spec.bg} ${previewRing} ${
        selected ? "shadow-sm" : "shadow-2xs"
      }`}
    >
      <NodeResizer
        isVisible={Boolean(selected && onResizeContainer)}
        minWidth={160}
        minHeight={96}
        lineClassName="!border !border-sky-400/85"
        handleClassName="!h-2 !w-2 !rounded-full !border !border-sky-500 !bg-white"
        onResizeEnd={(_ev, params) => {
          onResizeContainer?.(id, params.x, params.y, params.width, params.height);
        }}
      />
      <div
        className={`p2a-container-drag-handle pointer-events-auto flex cursor-grab items-center justify-between gap-2 px-2 py-1 text-xs font-semibold active:cursor-grabbing ${spec.headerBg} ${spec.headerText}`}
        style={{ minHeight: Math.max(24, Math.min(d.headerHeight || 28, 36)) }}
      >
        <div className="flex min-w-0 items-center gap-1.5">
          {spec.minimalHeader ? null : groupIconUrl ? (
            <img
              src={groupIconUrl}
              alt={d.label}
              className="h-5 w-5 shrink-0 object-contain"
              draggable={false}
            />
          ) : (
            <ContainerIcon kind={d.kind} />
          )}
          <span className="truncate">{d.label}</span>
          {d.subtitle ? (
            <span className="truncate text-[10px] font-normal opacity-80">({d.subtitle})</span>
          ) : null}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {d.previewStatus ? (
            <span
              data-preview-badge={d.previewStatus}
              className={`rounded px-1.5 py-0.5 text-[9px] font-bold tracking-wider text-white ${
                d.previewStatus === "added"
                  ? "bg-emerald-500"
                  : d.previewStatus === "updated"
                    ? "bg-amber-500"
                    : "bg-rose-600"
              }`}
            >
              {d.previewStatus === "added" ? "+ NEW" : d.previewStatus === "updated" ? "MOD" : "DEL"}
            </span>
          ) : null}
          {!spec.minimalHeader && d.label.trim().toLowerCase() !== spec.badge.trim().toLowerCase() ? (
            <span className={`rounded px-1.5 py-0.5 text-[9px] uppercase tracking-wider ${spec.badgeBg}`}>
              {spec.badge}
            </span>
          ) : null}
        </div>
      </div>
      <Handle type="target" position={Position.Left} className="!h-1 !w-1 !border-0 !bg-transparent" />
      <Handle type="source" position={Position.Right} className="!h-1 !w-1 !border-0 !bg-transparent" />
    </div>
  );
};

const QUICK_CONNECT_DIRS: ReadonlyArray<{
  dir: QuickConnectDirection;
  position: Position;
  offsetStyle: React.CSSProperties;
  label: string;
}> = [
  { dir: "top", position: Position.Top, offsetStyle: { top: -14 }, label: "Click to add or drag to connect above" },
  { dir: "right", position: Position.Right, offsetStyle: { right: -14 }, label: "Click to add or drag to connect right" },
  { dir: "bottom", position: Position.Bottom, offsetStyle: { bottom: -14 }, label: "Click to add or drag to connect below" },
  { dir: "left", position: Position.Left, offsetStyle: { left: -14 }, label: "Click to add or drag to connect left" }
];

export const AwsServiceNode: React.FC<NodeProps> = ({ id, data, selected }) => {
  const d = data as AwsServiceNodeData;
  const api = useContext(CanvasApiContext);
  const canvasTheme = useContext(CanvasThemeContext);
  const quickConnect = useContext(CanvasQuickConnectContext);
  const [iconUrl, setIconUrl] = useState<string | null>(null);
  const [hovered, setHovered] = useState(false);
  const [descLookup, setDescLookup] = useState<((slug: string, label: string) => string) | null>(
    () => cachedDescLookup
  );
  const handleDownPosRef = useRef<{ x: number; y: number } | null>(null);

  useEffect(() => {
    if (!hovered || descLookup) return;
    let mounted = true;
    void loadAwsServiceDescriptionLookup().then((fn) => {
      if (mounted) setDescLookup(() => fn);
    });
    return () => {
      mounted = false;
    };
  }, [hovered, descLookup]);
  const selfNode = useInternalNode(id);
  const isConnecting = useConnection((c) => c.inProgress);
  const isApproachedTarget = useConnection((c) => {
    if (!c.inProgress || c.fromNode?.id === id) return false;
    if (c.toNode?.id === id) return true;
    const pos = selfNode?.internals?.positionAbsolute;
    const w = selfNode?.measured?.width ?? selfNode?.width ?? 0;
    const h = selfNode?.measured?.height ?? selfNode?.height ?? 0;
    if (!pos || w <= 0 || h <= 0 || !c.to) return false;
    const margin = 56;
    return (
      c.to.x >= pos.x - margin &&
      c.to.x <= pos.x + w + margin &&
      c.to.y >= pos.y - margin &&
      c.to.y <= pos.y + h + margin
    );
  });

  useEffect(() => {
    let mounted = true;
    if (api && d.iconAsset) {
      void api.fetchIconDataUrl(d.iconAsset).then((url) => {
        if (mounted) setIconUrl(url);
      });
    } else {
      setIconUrl(null);
    }
    return () => {
      mounted = false;
    };
  }, [api, d.iconAsset]);

  const badgeText = d.slug
    .replace(/^aws[_-]/i, "")
    .replace(/[_-]/g, " ")
    .slice(0, 14)
    .toUpperCase();

  // In Dark/System mode both canvas and translucent containers are dark -> bright white labels;
  // in Light mode both canvas and containers are light -> dark slate labels.
  const onDarkBackground = canvasTheme !== "light";
  const pickerOpenHere = quickConnect?.activeNodeId === id;
  const isValidDropTarget = isApproachedTarget;
  const showQuickControls = (!isConnecting && (hovered || pickerOpenHere)) || isApproachedTarget;
  const serviceDescription = descLookup
    ? descLookup(d.slug, d.label)
    : `Managed AWS cloud component (${d.label || d.slug}).`;

  const previewRing =
    d.previewStatus === "added"
      ? "rounded-sm ring-2 ring-emerald-400 ring-offset-2 ring-offset-transparent"
      : d.previewStatus === "updated"
        ? "rounded-sm ring-2 ring-amber-400 ring-offset-2 ring-offset-transparent"
        : d.previewStatus === "deleted"
          ? "rounded-sm ring-2 ring-rose-500/70 outline-2 outline-dashed outline-rose-400 opacity-50"
          : "";

  return (
    <div
      data-preview-status={d.previewStatus ?? undefined}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      className={`group relative flex h-full w-full cursor-grab items-center justify-center overflow-visible bg-transparent transition-transform active:cursor-grabbing ${
        previewRing ||
        (d.bottleneck
          ? "rounded-sm ring-2 ring-red-500 ring-offset-2 ring-offset-transparent"
          : selected
            ? "rounded-sm ring-2 ring-[#FF9900] ring-offset-2 ring-offset-transparent"
            : "")
      }`}
    >
      {d.previewStatus ? (
        <span
          data-preview-badge={d.previewStatus}
          className={`pointer-events-none absolute -top-2.5 -right-2.5 z-20 rounded px-1 py-0.5 text-[8px] font-bold leading-none tracking-wider text-white shadow-xs ${
            d.previewStatus === "added"
              ? "bg-emerald-500"
              : d.previewStatus === "updated"
                ? "bg-amber-500"
                : "bg-rose-600"
          }`}
        >
          {d.previewStatus === "added" ? "+ NEW" : d.previewStatus === "updated" ? "MOD" : "DEL"}
        </span>
      ) : null}
      {/* Invisible hover bridge so moving from icon to any '+' handle never flickers */}
      {showQuickControls ? (
        <div className="pointer-events-auto absolute -inset-5 -z-10" aria-hidden="true" />
      ) : null}

      {/* Subtle rounded-square hover frame matching quick-connect UX */}
      {showQuickControls && !selected && !d.bottleneck ? (
        <div
          aria-hidden="true"
          className={`pointer-events-none absolute -inset-1.5 rounded-xl border-2 transition-opacity ${
            onDarkBackground ? "border-slate-400/70" : "border-slate-500/60"
          }`}
        />
      ) : null}

      {d.bottleneck ? (
        <span
          title="Simulation bottleneck"
          className="absolute -top-2 -left-2 z-10 inline-flex h-4 w-4 items-center justify-center rounded-full bg-red-600 text-white shadow-xs"
        >
          <AlertTriangle className="h-2.5 w-2.5" />
        </span>
      ) : null}

      {iconUrl ? (
        <img
          src={iconUrl}
          alt={d.label}
          data-aws-icon="official"
          className="h-full w-full object-contain drop-shadow-xs"
          draggable={false}
        />
      ) : (
        <div
          className={`flex h-full w-full items-center justify-center rounded-md border ${
            onDarkBackground
              ? "border-slate-600 bg-slate-800/90 text-slate-200"
              : "border-slate-300 bg-slate-100 text-[#232F3E]"
          }`}
        >
          <Server className="h-6 w-6" />
        </div>
      )}

      {/* 4 directional '+' React Flow Handles: click to quick-add new service, or press-and-drag to connect to another icon's '+' */}
      {QUICK_CONNECT_DIRS.map(({ dir, position, offsetStyle, label }) => (
        <Handle
          key={dir}
          id={dir}
          type="source"
          position={position}
          style={offsetStyle}
          role="button"
          aria-label={label}
          title={label}
          data-quick-connect={dir}
          onMouseDown={(e) => {
            handleDownPosRef.current = { x: e.clientX, y: e.clientY };
          }}
          onClick={(e) => {
            e.stopPropagation();
            const down = handleDownPosRef.current;
            handleDownPosRef.current = null;
            if (down && Math.hypot(e.clientX - down.x, e.clientY - down.y) >= 5) {
              return;
            }
            quickConnect?.openPicker(id, dir, e.currentTarget.getBoundingClientRect());
          }}
          className={`!z-30 !flex !h-5 !w-5 !cursor-crosshair !items-center !justify-center !rounded-full !border shadow-sm transition-all duration-150 ${
            showQuickControls
              ? "opacity-100 pointer-events-auto"
              : "opacity-0 pointer-events-none"
          } ${
            isValidDropTarget
              ? onDarkBackground
                ? "!border-[#FF9900] !bg-[#0b1628]/95 !text-[#FF9900] ring-2 ring-[#FF9900]/35 hover:!bg-[#FF9900] hover:!text-slate-950"
                : "!border-[#FF9900] !bg-amber-50 !text-[#FF9900] ring-2 ring-[#FF9900]/30 hover:!bg-[#FF9900] hover:!text-white"
              : onDarkBackground
                ? "!border-slate-400/80 !bg-[#0b1628]/95 !text-slate-200 hover:!border-[#FF9900] hover:!bg-[#FF9900] hover:!text-slate-950"
                : "!border-slate-400 !bg-white/95 !text-slate-700 hover:!border-[#FF9900] hover:!bg-[#FF9900] hover:!text-white"
          }`}
        >
          <Plus className="pointer-events-none h-3 w-3" strokeWidth={2.5} />
        </Handle>
      ))}

      {/* Hover Info Tooltip Card (appears without clicking; hidden while dragging a connection or picker is open) */}
      {hovered && !pickerOpenHere && !isConnecting ? (
        <div
          role="tooltip"
          data-testid="service-hover-tooltip"
          className={`pointer-events-none absolute top-1/2 left-[calc(100%+26px)] z-50 w-64 -translate-y-1/2 rounded-xl border px-3.5 py-2.5 text-left shadow-2xl ${
            onDarkBackground
              ? "border-slate-700/90 bg-[#091220]/96 text-slate-100"
              : "border-slate-200 bg-white/98 text-slate-900"
          }`}
        >
          <div className="text-sm font-bold leading-snug">{d.label}</div>
          <p
            className={`mt-1 text-xs leading-relaxed ${
              onDarkBackground ? "text-slate-300" : "text-slate-600"
            }`}
          >
            {serviceDescription}
          </p>
        </div>
      ) : null}

      <div className="pointer-events-none absolute top-full left-1/2 mt-2 flex w-max max-w-[140px] -translate-x-1/2 flex-col items-center text-center">
        <span
          className={`w-full truncate text-[11px] font-semibold leading-tight ${
            onDarkBackground
              ? "text-slate-100 [text-shadow:0_1px_2px_rgba(0,0,0,0.85)]"
              : "text-slate-900"
          }`}
        >
          {d.label}
        </span>
        {d.subtitle ? (
          <span
            className={`w-full truncate text-[9px] font-medium leading-tight ${
              onDarkBackground
                ? "text-slate-300 [text-shadow:0_1px_2px_rgba(0,0,0,0.85)]"
                : "text-slate-600"
            }`}
          >
            {d.subtitle}
          </span>
        ) : !iconUrl ? (
          <span
            className={`w-full truncate text-[9px] font-medium tracking-tight ${
              onDarkBackground ? "text-slate-400" : "text-slate-500"
            }`}
          >
            {badgeText}
          </span>
        ) : null}
      </div>
    </div>
  );
};

function sideToRfPosition(side: EdgeSide): Position {
  switch (side) {
    case "top":
      return Position.Top;
    case "right":
      return Position.Right;
    case "bottom":
      return Position.Bottom;
    case "left":
      return Position.Left;
  }
}

/** Angle (degrees) for an arrowhead whose tip points straight INTO `side` of a node. */
function entryArrowAngle(side: EdgeSide): number {
  switch (side) {
    case "left":
      return 0; // entering left side -> pointing right
    case "right":
      return 180; // entering right side -> pointing left
    case "top":
      return 90; // entering top side -> pointing down
    case "bottom":
      return -90; // entering bottom side -> pointing up
  }
}

/** Pulls the SVG path endpoint back slightly so the stroke cap never pokes past the arrowhead tip. */
function pullBackEndpoint(x: number, y: number, side: EdgeSide, amount: number): { x: number; y: number } {
  switch (side) {
    case "left":
      return { x: x - amount, y };
    case "right":
      return { x: x + amount, y };
    case "top":
      return { x, y: y - amount };
    case "bottom":
      return { x, y: y + amount };
  }
}

function rfPositionToSide(pos: Position | undefined): EdgeSide {
  switch (pos) {
    case Position.Top:
      return "top";
    case Position.Right:
      return "right";
    case Position.Bottom:
      return "bottom";
    case Position.Left:
    default:
      return "left";
  }
}

export const OrthogonalRustEdge: React.FC<EdgeProps> = ({
  id,
  source,
  target,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  data,
  selected
}) => {
  const d = (data ?? {}) as Partial<OrthogonalRustEdgeData>;
  const srcNode = useInternalNode(source);
  const tgtNode = useInternalNode(target);
  const canvasTheme = useContext(CanvasThemeContext);
  const isDark = canvasTheme !== "light";

  const srcAbs = srcNode?.internals?.positionAbsolute;
  const tgtAbs = tgtNode?.internals?.positionAbsolute;
  const sw = srcNode?.measured?.width ?? srcNode?.width ?? 0;
  const sh = srcNode?.measured?.height ?? srcNode?.height ?? 0;
  const tw = tgtNode?.measured?.width ?? tgtNode?.width ?? 0;
  const th = tgtNode?.measured?.height ?? tgtNode?.height ?? 0;

  let srcSide: EdgeSide = rfPositionToSide(sourcePosition);
  let tgtSide: EdgeSide = rfPositionToSide(targetPosition);
  let eSrcX = sourceX;
  let eSrcY = sourceY;
  let eTgtX = targetX;
  let eTgtY = targetY;

  if (srcAbs && tgtAbs && sw > 0 && sh > 0 && tw > 0 && th > 0) {
    const routed = computeSmartEdgeRoute(
      { x: srcAbs.x, y: srcAbs.y, w: sw, h: sh, isService: srcNode?.type === "awsService" },
      { x: tgtAbs.x, y: tgtAbs.y, w: tw, h: th, isService: tgtNode?.type === "awsService" }
    );
    srcSide = routed.srcSide;
    tgtSide = routed.tgtSide;
    eSrcX = routed.srcX;
    eSrcY = routed.srcY;
    eTgtX = routed.tgtX;
    eTgtY = routed.tgtY;
  }

  const direction = (d.direction ?? "one_way").toLowerCase();
  const showEndArrow = direction !== "none";
  const showStartArrow = direction === "bidirectional";

  const pathStart = showStartArrow ? pullBackEndpoint(eSrcX, eSrcY, srcSide, 3) : { x: eSrcX, y: eSrcY };
  const pathEnd = showEndArrow ? pullBackEndpoint(eTgtX, eTgtY, tgtSide, 3) : { x: eTgtX, y: eTgtY };

  const [edgePath, labelX, labelY] = getSmoothStepPath({
    sourceX: pathStart.x,
    sourceY: pathStart.y,
    sourcePosition: sideToRfPosition(srcSide),
    targetX: pathEnd.x,
    targetY: pathEnd.y,
    targetPosition: sideToRfPosition(tgtSide),
    borderRadius: 12,
    offset: 24
  });

  const isPreviewAdded = d.previewStatus === "added";
  const isDashed =
    isPreviewAdded ||
    d.style === "dashed" ||
    d.relation === "async" ||
    d.relation === "event" ||
    d.relation === "event_trigger" ||
    d.relation === "publishes";

  const strokeColor = isPreviewAdded
    ? isDark
      ? "#34d399"
      : "#10b981"
    : selected
      ? "#FF9900"
      : isDark
        ? "#94a3b8"
        : "#475569";

  return (
    <>
      <BaseEdge
        id={id}
        path={edgePath}
        style={{
          stroke: strokeColor,
          strokeWidth: isPreviewAdded || selected ? 2.4 : 1.85,
          strokeLinecap: "round",
          strokeLinejoin: "round",
          strokeDasharray: isDashed ? "6 4" : undefined
        }}
      />
      {showEndArrow ? (
        <polygon
          points="0,0 -9,-4.2 -7,0 -9,4.2"
          fill={strokeColor}
          transform={`translate(${eTgtX},${eTgtY}) rotate(${entryArrowAngle(tgtSide)})`}
        />
      ) : null}
      {showStartArrow ? (
        <polygon
          points="0,0 -9,-4.2 -7,0 -9,4.2"
          fill={strokeColor}
          transform={`translate(${eSrcX},${eSrcY}) rotate(${entryArrowAngle(srcSide)})`}
        />
      ) : null}
      {d.label ? (
        <EdgeLabelRenderer>
          <div
            style={{
              position: "absolute",
              transform: `translate(-50%, -50%) translate(${labelX}px,${labelY}px)`,
              pointerEvents: "none"
            }}
            className={`rounded-md border px-1.5 py-0.5 text-[10px] font-medium shadow-xs ${
              isDark
                ? "border-slate-700/80 bg-[#0b1628]/92 text-slate-200"
                : "border-slate-200 bg-white/95 text-slate-700"
            }`}
          >
            {d.label}
          </div>
        </EdgeLabelRenderer>
      ) : null}
    </>
  );
};

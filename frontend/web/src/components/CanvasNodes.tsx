import React, { createContext, useContext, useEffect, useState } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  Handle,
  Position,
  type EdgeProps,
  type NodeProps
} from "@xyflow/react";
import { AlertTriangle, Cloud, Layers, Lock, Network, Pin, Server, Shield } from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type {
  AwsContainerNodeData,
  AwsServiceNodeData,
  OrthogonalRustEdgeData
} from "../canvas/layoutAdapter";

export const CanvasApiContext = createContext<LocalCanvasApiClient | null>(null);

interface ContainerStyleSpec {
  border: string;
  bg: string;
  headerBg: string;
  headerText: string;
  badge: string;
}

function getContainerStyle(kind: string): ContainerStyleSpec {
  const k = kind.toLowerCase();
  if (k.includes("aws_cloud") || k === "cloud") {
    return {
      border: "border-[#232F3E] border-2 border-solid",
      bg: "bg-slate-50/60",
      headerBg: "bg-[#232F3E]",
      headerText: "text-white",
      badge: "AWS Cloud"
    };
  }
  if (k.includes("region")) {
    return {
      border: "border-cyan-700 border-2 border-dashed",
      bg: "bg-cyan-50/30",
      headerBg: "bg-cyan-700/90",
      headerText: "text-white",
      badge: "Region"
    };
  }
  if (k.includes("vpc")) {
    return {
      border: "border-emerald-700 border-2 border-solid",
      bg: "bg-emerald-50/35",
      headerBg: "bg-emerald-700",
      headerText: "text-white",
      badge: "VPC"
    };
  }
  if (k.includes("public_subnet")) {
    return {
      border: "border-green-600 border border-solid",
      bg: "bg-green-50/45",
      headerBg: "bg-green-600/15",
      headerText: "text-green-900",
      badge: "Public Subnet"
    };
  }
  if (k.includes("private_subnet") || k.includes("subnet")) {
    return {
      border: "border-indigo-600 border border-solid",
      bg: "bg-indigo-50/45",
      headerBg: "bg-indigo-600/15",
      headerText: "text-indigo-900",
      badge: "Private Subnet"
    };
  }
  if (k.includes("availability_zone") || k === "az") {
    return {
      border: "border-sky-500 border border-dashed",
      bg: "bg-sky-50/25",
      headerBg: "bg-sky-500/10",
      headerText: "text-sky-900",
      badge: "AZ"
    };
  }
  if (k.includes("security_group")) {
    return {
      border: "border-rose-500 border border-dashed",
      bg: "bg-rose-50/25",
      headerBg: "bg-rose-500/10",
      headerText: "text-rose-900",
      badge: "Security Group"
    };
  }
  return {
    border: "border-slate-400 border border-dashed",
    bg: "bg-slate-100/35",
    headerBg: "bg-slate-200/80",
    headerText: "text-slate-800",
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

export const AwsContainerNode: React.FC<NodeProps> = ({ data, selected }) => {
  const d = data as AwsContainerNodeData;
  const spec = getContainerStyle(d.kind);
  return (
    <div
      className={`h-full w-full rounded-lg transition-shadow ${spec.border} ${spec.bg} ${
        selected ? "ring-2 ring-[#FF9900] ring-offset-1 shadow-md" : "shadow-xs"
      }`}
    >
      <div
        className={`flex items-center justify-between gap-2 rounded-t-[6px] px-2.5 py-1 text-xs font-semibold ${spec.headerBg} ${spec.headerText}`}
        style={{ minHeight: Math.max(24, Math.min(d.headerHeight || 28, 36)) }}
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <ContainerIcon kind={d.kind} />
          <span className="truncate">{d.label}</span>
          {d.subtitle ? (
            <span className="truncate text-[10px] font-normal opacity-80">({d.subtitle})</span>
          ) : null}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {d.pinned ? (
            <span
              title="Pinned manual layout override"
              className="inline-flex items-center gap-0.5 rounded bg-amber-400/90 px-1 py-0.5 text-[9px] font-bold text-slate-900"
            >
              <Pin className="h-2.5 w-2.5" /> PIN
            </span>
          ) : null}
          <span className="rounded bg-black/15 px-1.5 py-0.5 text-[9px] uppercase tracking-wider">
            {spec.badge}
          </span>
        </div>
      </div>
      <Handle type="target" position={Position.Left} className="!h-1 !w-1 !border-0 !bg-transparent" />
      <Handle type="source" position={Position.Right} className="!h-1 !w-1 !border-0 !bg-transparent" />
    </div>
  );
};

export const AwsServiceNode: React.FC<NodeProps> = ({ data, selected }) => {
  const d = data as AwsServiceNodeData;
  const api = useContext(CanvasApiContext);
  const [iconUrl, setIconUrl] = useState<string | null>(null);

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
    .slice(0, 12)
    .toUpperCase();

  return (
    <div
      className={`group relative flex h-full w-full flex-col items-center justify-center rounded-lg border bg-white px-2 py-1.5 text-center transition-all ${
        d.bottleneck
          ? "border-red-600 ring-2 ring-red-500/70 shadow-md"
          : selected
            ? "border-[#FF9900] ring-2 ring-[#FF9900]/60 shadow-md"
            : "border-slate-300 shadow-xs hover:border-slate-400 hover:shadow-sm"
      }`}
    >
      {d.pinned ? (
        <span
          title="Pinned manual position"
          className="absolute -top-2 -right-2 inline-flex h-4 w-4 items-center justify-center rounded-full bg-amber-400 text-slate-900 shadow-xs"
        >
          <Pin className="h-2.5 w-2.5" />
        </span>
      ) : null}

      {d.bottleneck ? (
        <span
          title="Simulation bottleneck"
          className="absolute -top-2 -left-2 inline-flex h-4 w-4 items-center justify-center rounded-full bg-red-600 text-white shadow-xs"
        >
          <AlertTriangle className="h-2.5 w-2.5" />
        </span>
      ) : null}

      <div className="mb-1 flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-slate-100">
        {iconUrl ? (
          <img
            src={iconUrl}
            alt={d.label}
            className="h-7 w-7 object-contain"
            draggable={false}
          />
        ) : (
          <Server className="h-4 w-4 text-[#232F3E]" />
        )}
      </div>

      <div className="w-full truncate text-[11px] font-semibold leading-tight text-slate-900">
        {d.label}
      </div>
      <div className="w-full truncate text-[9px] font-medium tracking-tight text-slate-500">
        {d.subtitle || badgeText}
      </div>

      <Handle type="target" position={Position.Left} className="!h-1 !w-1 !border-0 !bg-transparent" />
      <Handle type="source" position={Position.Right} className="!h-1 !w-1 !border-0 !bg-transparent" />
    </div>
  );
};

export const OrthogonalRustEdge: React.FC<EdgeProps> = ({
  id,
  sourceX,
  sourceY,
  targetX,
  targetY,
  data,
  selected
}) => {
  const d = (data ?? {}) as Partial<OrthogonalRustEdgeData>;
  const pts = d.points && d.points.length >= 2
    ? d.points
    : [
        { x: sourceX, y: sourceY },
        { x: targetX, y: targetY }
      ];

  const path = pts
    .map((pt, idx) => `${idx === 0 ? "M" : "L"} ${pt.x} ${pt.y}`)
    .join(" ");

  const isDashed =
    d.style === "dashed" ||
    d.relation === "async" ||
    d.relation === "event" ||
    d.relation === "publishes";

  // Compute label anchor: Rust labelRect center if provided, else midpoint of middle segment.
  let labelX = (pts[0].x + pts[pts.length - 1].x) / 2;
  let labelY = (pts[0].y + pts[pts.length - 1].y) / 2;
  if (d.labelRect) {
    labelX = d.labelRect.x + d.labelRect.w / 2;
    labelY = d.labelRect.y + d.labelRect.h / 2;
  } else if (pts.length >= 2) {
    const mid = Math.floor((pts.length - 1) / 2);
    labelX = (pts[mid].x + pts[mid + 1].x) / 2;
    labelY = (pts[mid].y + pts[mid + 1].y) / 2;
  }

  // Tiny inline SVG arrowhead at final segment end.
  const end = pts[pts.length - 1];
  const prev = pts[pts.length - 2];
  const angleDeg = (Math.atan2(end.y - prev.y, end.x - prev.x) * 180) / Math.PI;
  const strokeColor = selected ? "#FF9900" : "#334155";

  return (
    <>
      <BaseEdge
        id={id}
        path={path}
        style={{
          stroke: strokeColor,
          strokeWidth: selected ? 2.4 : 1.7,
          strokeDasharray: isDashed ? "6 4" : undefined
        }}
      />
      <polygon
        points="0,0 -7,-3.5 -7,3.5"
        fill={strokeColor}
        transform={`translate(${end.x},${end.y}) rotate(${angleDeg})`}
      />
      {d.label ? (
        <EdgeLabelRenderer>
          <div
            style={{
              position: "absolute",
              transform: `translate(-50%, -50%) translate(${labelX}px,${labelY}px)`,
              pointerEvents: "none"
            }}
            className="rounded border border-slate-200 bg-white/95 px-1.5 py-0.5 text-[10px] font-medium text-slate-700 shadow-xs"
          >
            {d.label}
          </div>
        </EdgeLabelRenderer>
      ) : null}
    </>
  );
};

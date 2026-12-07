import React, { Suspense, useContext, useRef, useState } from "react";
import {
  Handle,
  Position,
  useConnection,
  useInternalNode,
  type NodeProps
} from "@xyflow/react";
import { AlertTriangle, Plus, Server } from "lucide-react";

import {
  lookupServiceDescription,
  type AwsServiceNodeData,
  type QuickConnectDirection
} from "../../canvas/layoutAdapter";
import { useAwsIcon } from "../../hooks/useAwsIcon";
import {
  CanvasIconContext,
  CanvasInlineRenameContext,
  CanvasQuickConnectContext,
  CanvasServiceMetadataContext,
  CanvasThemeContext,
  PREVIEW_BADGE_BG,
  PREVIEW_BADGE_LABEL,
  PREVIEW_RING
} from "./canvasContext";

const InlineRenameInput = React.lazy(() =>
  import("./InlineRenameInput").then((m) => ({ default: m.InlineRenameInput }))
);

const QUICK_CONNECT_DIRS: ReadonlyArray<{
  dir: QuickConnectDirection;
  position: Position;
  offsetStyle: React.CSSProperties;
  label: string;
}> = (
  [
    ["top", Position.Top, { top: -14 }, "above"],
    ["right", Position.Right, { right: -14 }, "right"],
    ["bottom", Position.Bottom, { bottom: -14 }, "below"],
    ["left", Position.Left, { left: -14 }, "left"]
  ] as const
).map(([dir, position, offsetStyle, word]) => ({
  dir,
  position,
  offsetStyle,
  label: `Click to add or drag to connect ${word}`
}));

export const AwsServiceNode: React.FC<NodeProps> = ({ id, data, selected }) => {
  const d = data as AwsServiceNodeData;
  const iconLoader = useContext(CanvasIconContext);
  const { resolvedTheme } = useContext(CanvasThemeContext);
  const quickConnect = useContext(CanvasQuickConnectContext);
  const serviceMetadataIndex = useContext(CanvasServiceMetadataContext);
  const inlineRename = useContext(CanvasInlineRenameContext);
  const iconUrl = useAwsIcon(iconLoader, d.iconAsset);
  const [hovered, setHovered] = useState(false);
  const [editing, setEditing] = useState(false);
  const canRename = Boolean(inlineRename && !inlineRename.disabled);
  const handleDownPosRef = useRef<{ x: number; y: number } | null>(null);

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

  const badgeText = d.slug
    .replace(/^aws[_-]/i, "")
    .replace(/[_-]/g, " ")
    .slice(0, 14)
    .toUpperCase();

  const onDarkBackground = resolvedTheme === "dark";
  const invertForDark =
    onDarkBackground &&
    (d.iconAsset?.includes("general-icons/") || /^(users?|client|internet)$/i.test(d.slug));
  const pickerOpenHere = quickConnect?.activeNodeId === id;
  const showQuickControls = (!isConnecting && (hovered || pickerOpenHere)) || isApproachedTarget;
  const serviceDescription = lookupServiceDescription(d.slug, d.label, serviceMetadataIndex);

  const ringBase = "rounded-sm ring-2 ring-offset-2 ring-offset-transparent";
  const previewRing =
    d.previewStatus === "deleted"
      ? "rounded-sm ring-2 ring-rose-500/70 outline-2 outline-dashed outline-rose-400 opacity-50"
      : d.previewStatus && PREVIEW_RING[d.previewStatus]
        ? `${ringBase} ${PREVIEW_RING[d.previewStatus]}`
        : "";

  return (
    <div
      data-preview-status={d.previewStatus ?? undefined}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      className={`group relative flex h-full w-full cursor-grab items-center justify-center overflow-visible bg-transparent transition-transform active:cursor-grabbing ${
        previewRing ||
        (d.bottleneck ? `${ringBase} ring-red-500` : selected ? `${ringBase} ring-[#FF9900]` : "")
      }`}
    >
      {d.previewStatus ? (
        <span
          data-preview-badge={d.previewStatus}
          className={`pointer-events-none absolute -top-2.5 -right-2.5 z-20 rounded px-1 py-0.5 text-[8px] font-bold leading-none tracking-wider text-white shadow-xs ${PREVIEW_BADGE_BG[d.previewStatus] ?? "bg-rose-600"}`}
        >
          {PREVIEW_BADGE_LABEL[d.previewStatus] ?? "DEL"}
        </span>
      ) : null}

      {showQuickControls ? (
        <div className="pointer-events-auto absolute -inset-5 -z-10" aria-hidden="true" />
      ) : null}

      {showQuickControls && !selected && !d.bottleneck ? (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -inset-1.5 rounded-xl border-2 border-[var(--p2a-border-strong)] transition-opacity"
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
          data-icon-inverted={invertForDark ? "true" : undefined}
          className={`h-full w-full object-contain drop-shadow-xs${invertForDark ? " brightness-0 invert opacity-95" : ""}`}
          draggable={false}
        />
      ) : (
        <div className="p2a-card flex h-full w-full items-center justify-center rounded-md border">
          <Server className="h-6 w-6" />
        </div>
      )}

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
            isApproachedTarget
              ? "!border-[#FF9900] !bg-[var(--p2a-accent-bg)] !text-[#FF9900] ring-2 ring-[#FF9900]/35 hover:!bg-[#FF9900] hover:!text-slate-950"
              : "!border-[var(--p2a-border-strong)] !bg-[var(--p2a-surface)] !text-[var(--p2a-text-secondary)] hover:!border-[#FF9900] hover:!bg-[#FF9900] hover:!text-slate-950"
          }`}
        >
          <Plus className="pointer-events-none h-3 w-3" strokeWidth={2.5} />
        </Handle>
      ))}

      {hovered && !pickerOpenHere && !isConnecting ? (
        <div
          role="tooltip"
          data-testid="service-hover-tooltip"
          className="p2a-drawer pointer-events-none absolute top-1/2 left-[calc(100%+26px)] z-50 w-64 -translate-y-1/2 rounded-xl border px-3.5 py-2.5 text-left shadow-2xl"
        >
          <div className="text-sm font-bold leading-snug text-[var(--p2a-text)]">{d.label}</div>
          <p className="mt-1 text-xs leading-relaxed text-[var(--p2a-text-secondary)]">
            {serviceDescription}
          </p>
        </div>
      ) : null}

      <div className="pointer-events-none absolute top-full left-1/2 mt-2 flex w-max max-w-[140px] -translate-x-1/2 flex-col items-center text-center">
        {editing && canRename ? (
          <Suspense fallback={null}>
            <InlineRenameInput
              initialValue={d.label}
              ariaLabel={`Rename ${d.label}`}
              testId={`node-rename-input-${id}`}
              className="pointer-events-auto w-32 text-center"
              onCommit={(next) => {
                setEditing(false);
                inlineRename?.onRenameNode(id, next);
              }}
              onCancel={() => setEditing(false)}
            />
          </Suspense>
        ) : (
          <span
            data-testid={`node-label-${id}`}
            onDoubleClick={
              canRename
                ? (e) => {
                    e.stopPropagation();
                    e.preventDefault();
                    setEditing(true);
                  }
                : undefined
            }
            className={`${canRename ? "pointer-events-auto cursor-text " : ""}w-full truncate text-[11px] font-semibold leading-tight text-[var(--p2a-text)]`}
            style={{ textShadow: "var(--p2a-node-label-shadow)" }}
          >
            {d.label}
          </span>
        )}
        {d.subtitle ? (
          <span
            className="w-full truncate text-[9px] font-medium leading-tight text-[var(--p2a-text-secondary)]"
            style={{ textShadow: "var(--p2a-node-label-shadow)" }}
          >
            {d.subtitle}
          </span>
        ) : !iconUrl ? (
          <span className="w-full truncate text-[9px] font-medium tracking-tight text-[var(--p2a-text-muted)]">
            {badgeText}
          </span>
        ) : null}
      </div>
    </div>
  );
};

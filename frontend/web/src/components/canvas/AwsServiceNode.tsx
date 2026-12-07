import React, { Suspense, useContext, useRef, useState } from "react";
import {
  Handle,
  Position,
  useConnection,
  useInternalNode,
  type NodeProps
} from "@xyflow/react";
import { IcoAlert, IcoPlus, IcoServer } from "../SvgIcon";

import { lookupServiceDescription } from "../../canvas/containerPresentation";
import type { QuickConnectDirection } from "../../canvas/pinPatchBuilder";
import type { AwsServiceNodeData } from "../../canvas/viewModel";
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

const QC_DIRS: ReadonlyArray<{ dir: QuickConnectDirection; position: Position; offsetStyle: React.CSSProperties; label: string }> = (
  [["top", Position.Top, { top: -14 }, "above"], ["right", Position.Right, { right: -14 }, "right"], ["bottom", Position.Bottom, { bottom: -14 }, "below"], ["left", Position.Left, { left: -14 }, "left"]] as const
).map(([dir, position, offsetStyle, word]) => ({ dir, position, offsetStyle, label: `Add or connect ${word}` }));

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
    return Boolean(pos && w > 0 && h > 0 && c.to && c.to.x >= pos.x - 56 && c.to.x <= pos.x + w + 56 && c.to.y >= pos.y - 56 && c.to.y <= pos.y + h + 56);
  });

  const invertForDark = resolvedTheme === "dark" && (d.iconAsset?.includes("general-icons/") || /^(users?|client|internet)$/i.test(d.slug));
  const pickerOpenHere = quickConnect?.activeNodeId === id;
  const showQuickControls = (!isConnecting && (hovered || pickerOpenHere)) || isApproachedTarget;
  const serviceDescription = lookupServiceDescription(d.slug, d.label, serviceMetadataIndex);
  const previewRing =
    d.previewStatus === "deleted"
      ? "rounded-sm p2a-del-ring outline-2 outline-dashed outline-red-400"
      : d.previewStatus && PREVIEW_RING[d.previewStatus]
        ? `rounded-sm ${PREVIEW_RING[d.previewStatus]}`
        : "";

  return (
    <div
      data-preview-status={d.previewStatus ?? undefined}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      className={`group relative flex h-full w-full cursor-grab items-center justify-center overflow-visible bg-transparent p2a-tr active:cursor-grabbing ${
        previewRing ||
        (d.bottleneck ? "rounded-sm p2a-ring outline-red-500" : selected ? "rounded-sm p2a-ring outline-amber-500" : "")
      }`}
    >
      {d.previewStatus ? (
        <span
          data-preview-badge={d.previewStatus}
          className={`pointer-events-none absolute -top-2.5 -right-2.5 z-20 rounded px-1 py-0.5 text-[8px] font-bold leading-none tracking-wider text-white p2a-sh ${PREVIEW_BADGE_BG[d.previewStatus] ?? "bg-red-600"}`}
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
          className="pointer-events-none absolute -inset-1.5 rounded-xl border-2 p2a-bdr-st p2a-tr"
        />
      ) : null}

      {d.bottleneck ? (
        <span
          title="Simulation bottleneck"
          className="p2a-sh absolute -top-2 -left-2 z-10 inline-flex h-4 w-4 items-center justify-center rounded-full bg-red-600 text-white"
        >
          <IcoAlert className="h-2.5 w-2.5" />
        </span>
      ) : null}

      {iconUrl ? (
        <img
          src={iconUrl}
          alt={d.label}
          data-aws-icon="official"
          data-icon-inverted={invertForDark ? "true" : undefined}
          className={`h-full w-full object-contain${invertForDark ? " brightness-0 invert opacity-95" : ""}`}
          draggable={false}
        />
      ) : (
        <div className="p2a-card flex h-full w-full items-center justify-center rounded-md border">
          <IcoServer className="h-6 w-6" />
        </div>
      )}

      {QC_DIRS.map(({ dir, position, offsetStyle, label }) => (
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
          data-approached={isApproachedTarget ? "true" : undefined}
          className={`p2a-qc-handle ${
            showQuickControls ? "opacity-100 pointer-events-auto" : "opacity-0 pointer-events-none"
          } ${isApproachedTarget ? "p2a-qc-hit" : ""}`}
        >
          <IcoPlus className="pointer-events-none h-3 w-3" />
        </Handle>
      ))}

      {hovered && !pickerOpenHere && !isConnecting ? (
        <div
          role="tooltip"
          data-testid="service-hover-tooltip"
          className="p2a-drawer p2a-sh pointer-events-none absolute top-1/2 left-[calc(100%+26px)] z-50 w-64 -translate-y-1/2 rounded-lg border px-3 py-2 text-left"
        >
          <div className="text-sm font-bold leading-snug p2a-txt">{d.label}</div>
          <p className="mt-1 text-xs leading-relaxed p2a-sub">
            {serviceDescription}
          </p>
        </div>
      ) : null}

      <div className="pointer-events-none absolute top-full left-1/2 mt-2 flex w-max max-w-36 -translate-x-1/2 flex-col items-center text-center">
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
            className={`${canRename ? "pointer-events-auto cursor-text " : ""}w-full truncate p2a-sm font-semibold leading-tight p2a-txt`}
            style={{ textShadow: "var(--p2a-node-label-shadow)" }}
          >
            {d.label}
          </span>
        )}
        {d.subtitle ? (
          <span
            className="w-full truncate p2a-xs font-medium leading-tight p2a-sub"
            style={{ textShadow: "var(--p2a-node-label-shadow)" }}
          >
            {d.subtitle}
          </span>
        ) : !iconUrl ? (
          <span className="w-full truncate p2a-xs font-medium tracking-tight p2a-muted">
            {d.slug.replace(/^aws[_-]/i, "").replace(/[_-]/g, " ").slice(0, 14).toUpperCase()}
          </span>
        ) : null}
      </div>
    </div>
  );
};

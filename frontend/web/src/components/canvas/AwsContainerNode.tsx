import React, { Suspense, useContext, useState } from "react";
import { Handle, NodeResizer, Position, type NodeProps } from "@xyflow/react";
import { getContainerStyle } from "../../canvas/containerPresentation";
import type { AwsContainerNodeData } from "../../canvas/viewModel";
import { useAwsIcon } from "../../hooks/useAwsIcon";
import { IcoCloud, IcoLayers, IcoLock, IcoShield } from "../SvgIcon";
import {
  CanvasIconContext,
  CanvasInlineRenameContext,
  CanvasResizeContext,
  CanvasThemeContext,
  PREVIEW_BADGE_BG,
  PREVIEW_BADGE_LABEL,
  PREVIEW_RING
} from "./canvasContext";

const InlineRenameInput = React.lazy(() =>
  import("./InlineRenameInput").then((m) => ({ default: m.InlineRenameInput }))
);

function ContainerFallbackIcon({ kind }: { kind: string }) {
  const k = kind.toLowerCase();
  if (k.includes("cloud")) return <IcoCloud className="h-3.5 w-3.5 shrink-0" />;
  if (k.includes("security")) return <IcoShield className="h-3.5 w-3.5 shrink-0" />;
  if (k.includes("private")) return <IcoLock className="h-3.5 w-3.5 shrink-0" />;
  if (k.includes("vpc") || k.includes("subnet")) return <IcoLayers className="h-3.5 w-3.5 shrink-0" />;
  return <IcoLayers className="h-3.5 w-3.5 shrink-0" />;
}

export const AwsContainerNode: React.FC<NodeProps> = ({ id, data, selected }) => {
  const d = data as AwsContainerNodeData;
  const { resolvedTheme } = useContext(CanvasThemeContext);
  const isDark = resolvedTheme === "dark";
  const spec = getContainerStyle(d.kind, isDark);
  const iconLoader = useContext(CanvasIconContext);
  const onResizeContainer = useContext(CanvasResizeContext);
  const inlineRename = useContext(CanvasInlineRenameContext);
  const [editing, setEditing] = useState(false);
  const canRename = Boolean(inlineRename && !inlineRename.disabled);
  const groupIconUrl = useAwsIcon(iconLoader, d.iconAsset);
  const subtitle = d.subtitle?.trim() ?? "";

  const previewRing = (d.previewStatus && PREVIEW_RING[d.previewStatus]) || "";

  return (
    <div
      data-preview-status={d.previewStatus ?? undefined}
      className={`pointer-events-none h-full w-full rounded-sm p2a-tr p2a-ck ${spec.cls} ${previewRing} ${
        selected ? "p2a-sh" : ""
      }`}
    >
      <NodeResizer
        isVisible={Boolean(selected && onResizeContainer)}
        minWidth={160}
        minHeight={96}
        lineClassName="border border-sky-400"
        handleClassName="h-2 w-2 rounded-full border border-sky-500 bg-white"
        onResizeEnd={(_ev, params) => {
          onResizeContainer?.(id, params.x, params.y, params.width, params.height);
        }}
      />
      <div
        data-header-height={d.headerHeight || 28}
        title={subtitle ? `${d.label} (${subtitle})` : d.label}
        className="p2a-container-drag-handle p2a-ck-hdr pointer-events-auto flex cursor-grab items-center justify-between gap-2 overflow-hidden whitespace-nowrap px-2 py-0 text-xs font-semibold active:cursor-grabbing"
        style={{ height: d.headerHeight || 28, boxSizing: "border-box", lineHeight: "16px" }}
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
            <ContainerFallbackIcon kind={d.kind} />
          )}
          {editing && canRename ? (
            <Suspense fallback={null}>
              <InlineRenameInput
                initialValue={d.label}
                ariaLabel={`Rename ${d.label}`}
                testId={`container-rename-input-${id}`}
                className="w-36 text-xs"
                onCommit={(next) => {
                  setEditing(false);
                  inlineRename?.onRenameContainer(id, next);
                }}
                onCancel={() => setEditing(false)}
              />
            </Suspense>
          ) : (
            <span
              data-testid={`container-label-${id}`}
              onDoubleClick={
                canRename
                  ? (e) => {
                      e.stopPropagation();
                      e.preventDefault();
                      setEditing(true);
                    }
                  : undefined
              }
              className={`truncate ${canRename ? "cursor-text" : ""}`}
            >
              {d.label}
            </span>
          )}
          {subtitle ? (
            <span
              data-testid={`container-subtitle-${id}`}
              className="truncate p2a-xs font-normal opacity-80"
            >
              ({subtitle})
            </span>
          ) : null}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {d.previewStatus ? (
            <span
              data-preview-badge={d.previewStatus}
              className={`rounded px-1.5 py-0.5 p2a-xs font-bold tracking-wider text-white ${PREVIEW_BADGE_BG[d.previewStatus] ?? "bg-red-600"}`}
            >
              {PREVIEW_BADGE_LABEL[d.previewStatus] ?? "DEL"}
            </span>
          ) : null}
          {!spec.minimalHeader &&
          d.label.trim().toLowerCase() !== spec.badge.trim().toLowerCase() ? (
            <span
              data-testid={`container-kind-badge-${id}`}
              className={`rounded px-1.5 py-0.5 p2a-xs font-medium uppercase tracking-wider ${spec.badgeBg}`}
            >
              {spec.badge}
            </span>
          ) : null}
        </div>
      </div>
      <Handle type="target" position={Position.Left} className="h-1 w-1 border-0 bg-transparent" />
      <Handle type="source" position={Position.Right} className="h-1 w-1 border-0 bg-transparent" />
    </div>
  );
};

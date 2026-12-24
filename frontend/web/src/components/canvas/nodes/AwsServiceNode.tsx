import React, { Suspense, useContext, useEffect, useState } from "react";
import {
  Handle,
  Position,
  useConnection,
  useInternalNode,
  type NodeProps
} from "@xyflow/react";
import { classifyFallbackIcon, IcoAlert, IcoCode, IcoPlus, IcoServer, IcoUser } from "../../SvgIcon";

import { lookupServiceDescription } from "../../../canvas/containerPresentation";
import type { QuickConnectDirection } from "../../../canvas/patches/pinPatchBuilder";
import type { AwsServiceNodeData } from "../../../canvas/viewModel";
import { useAwsIcon } from "../../../hooks/useAwsIcon";
import {
  CanvasInteractionContext,
  CanvasSelectionContext,
  memoPropsEqual,
  PREVIEW_BADGE_BG,
  PREVIEW_BADGE_LABEL,
  PREVIEW_RING
} from "../canvasContext";

const InlineRenameInput = React.lazy(() =>
  import("../controls/InlineRenameInput").then((m) => ({ default: m.InlineRenameInput }))
);

const renderTextLines = (lines: string[]) =>
  lines.length === 1 ? lines[0] : lines.map((line, i) => <span key={i} className="block whitespace-pre">{line}</span>);

const QC_DIRS: ReadonlyArray<{ dir: QuickConnectDirection; position: Position; offsetStyle: React.CSSProperties; label: string }> = (
  [["top", Position.Top, { top: -14 }, "above"], ["right", Position.Right, { right: -14 }, "right"], ["bottom", Position.Bottom, { bottom: -14 }, "below"], ["left", Position.Left, { left: -14 }, "left"]] as const
).map(([dir, position, offsetStyle, word]) => ({ dir, position, offsetStyle, label: `Add or connect ${word}` }));

const ServiceApproachDetector: React.FC<{ id: string; onChange: (hit: boolean) => void }> = ({
  id,
  onChange
}) => {
  const selfNode = useInternalNode(id);
  const hit = useConnection((c) => {
    if (!c.inProgress || c.fromNode?.id === id) return false;
    if (c.toNode?.id === id) return true;
    const pos = selfNode?.internals?.positionAbsolute;
    const w = selfNode?.measured?.width ?? selfNode?.width ?? 0;
    const h = selfNode?.measured?.height ?? selfNode?.height ?? 0;
    return Boolean(pos && w > 0 && h > 0 && c.to && c.to.x >= pos.x - 56 && c.to.x <= pos.x + w + 56 && c.to.y >= pos.y - 56 && c.to.y <= pos.y + h + 56);
  });
  useEffect(() => {
    onChange(hit);
    return () => onChange(false);
  }, [hit, onChange]);
  return null;
};

const AwsServiceNodeInner: React.FC<NodeProps> = ({ id, data, selected }) => {
  const d = data as AwsServiceNodeData;
  const {
    iconLoader,
    resolvedTheme,
    serviceMetadataIndex,
    nodeDisplayMode,
    playback,
    ministackBadges,
    onOpenMinistackConsole,
    inlineRename,
    openQuickConnectPicker
  } = useContext(CanvasInteractionContext);
  const { activeQuickConnectNodeId } = useContext(CanvasSelectionContext);
  const iconUrl = useAwsIcon(iconLoader, d.iconAsset);
  const [hovered, setHovered] = useState(false);
  const [flipTipLeft, setFlipTipLeft] = useState(false);
  const [editing, setEditing] = useState(false);
  const [approachedRaw, setApproachedRaw] = useState(false);
  const canRename = Boolean(inlineRename && !inlineRename.disabled);
  const wrapRef = React.useRef<HTMLDivElement | null>(null);
  const handleDownPosRef = React.useRef<{ x: number; y: number } | null>(null);

  const isConnecting = useConnection((c) => c.inProgress);
  const isApproachedTarget = isConnecting && approachedRaw;

  const invertForDark = resolvedTheme === "dark" && (d.iconAsset?.includes("general-icons/") || /^(users?|client|internet)$/i.test(d.slug));
  const pickerOpenHere = activeQuickConnectNodeId === id;
  const showQuickControls = (!isConnecting && (hovered || pickerOpenHere)) || isApproachedTarget;
  const serviceDescription = lookupServiceDescription(d.slug, d.label, serviceMetadataIndex);
  const labelLines = Array.isArray(d.labelLines) && d.labelLines.length > 0 ? d.labelLines : [d.label];
  const subtitleLines =
    Array.isArray(d.subtitleLines) && d.subtitleLines.length > 0
      ? d.subtitleLines
      : d.subtitle
        ? [d.subtitle]
        : [];
  const hasRustLabelRect = Boolean(d.labelRect && d.labelRect.w > 0 && d.labelRect.h > 0 && d.bodyRect);
  const isCardMode =
    nodeDisplayMode === "card" ||
    Boolean(d.labelRect && d.labelRect.w === 0 && d.labelRect.h === 0 && (d.width ?? 0) >= 120);
  const isKilled = Boolean(playback?.killedNodeIds.has(id));
  const isDownstreamUnreachable = Boolean(!isKilled && playback?.unreachableNodeIds?.has(id));
  const showChaosBtn = Boolean(playback?.chaosMode && playback?.onToggleKillNode);
  const msBadge = ministackBadges?.get(id) ?? null;
  const isMsDeployed = Boolean(msBadge && (msBadge.status === "deployed" || msBadge.status === "already_exists"));
  const labelBoxStyle: React.CSSProperties | undefined =
    hasRustLabelRect && d.labelRect && d.bodyRect
      ? {
          left: d.labelRect.x - d.bodyRect.x,
          top: d.labelRect.y - d.bodyRect.y,
          width: d.labelRect.w,
          minHeight: d.labelRect.h
        }
      : undefined;
  const labelAlignCls =
    d.labelPosition === "right"
      ? "items-start text-left"
      : d.labelPosition === "left"
        ? "items-end text-right"
        : "items-center text-center";
  const previewRing =
    d.previewStatus === "deleted"
      ? "rounded-sm p2a-del-ring"
      : d.previewStatus && PREVIEW_RING[d.previewStatus]
        ? `rounded-sm ${PREVIEW_RING[d.previewStatus]}`
        : "";

  const fallbackRole = iconUrl
    ? null
    : classifyFallbackIcon(d.kind, d.slug, d.label, d.subtitle ?? d.subtitleLines?.join(" "));
  const FallbackIco =
    fallbackRole === "code" ? IcoCode : fallbackRole === "user" ? IcoUser : IcoServer;

  const iconBlock = iconUrl ? (
    <img
      src={iconUrl}
      alt={d.label}
      data-aws-icon="official"
      data-icon-inverted={invertForDark ? "true" : undefined}
      className={`${isCardMode ? "h-6 w-6 shrink-0" : "h-full w-full"} object-contain${invertForDark ? " brightness-0 invert opacity-95" : ""}`}
      draggable={false}
    />
  ) : (
    <div
      data-fallback-icon={fallbackRole ?? undefined}
      className={isCardMode ? "p2a-bg-s flex h-6 w-6 shrink-0 items-center justify-center rounded border p2a-bdr" : "p2a-card flex h-full w-full items-center justify-center rounded-md border"}
    >
      <FallbackIco className={isCardMode ? "h-4 w-4" : "h-6 w-6"} />
    </div>
  );

  const txtSh = isCardMode ? undefined : { textShadow: "var(--p2a-node-label-shadow)" };
  const labelBlock = (
    <div
      data-node-display-mode={isCardMode ? undefined : "icon"}
      style={isCardMode ? undefined : labelBoxStyle ?? { transform: "translateX(-50%)" }}
      className={
        isCardMode
          ? "flex min-w-0 flex-1 flex-col justify-center text-left"
          : hasRustLabelRect
            ? `pointer-events-none absolute flex flex-col ${labelAlignCls}`
            : "pointer-events-none absolute top-full left-1/2 mt-2 flex w-max max-w-36 flex-col items-center text-center"
      }
    >
      {editing && canRename ? (
        <Suspense fallback={null}>
          <InlineRenameInput
            initialValue={d.label}
            ariaLabel={`Rename ${d.label}`}
            testId={`node-rename-input-${id}`}
            className={`pointer-events-auto ${isCardMode ? "w-full" : "w-32 text-center"}`}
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
          className={`${canRename ? "pointer-events-auto cursor-text " : ""}w-full p2a-nline font-semibold p2a-txt`}
          style={txtSh}
        >
          {renderTextLines(labelLines)}
        </span>
      )}
      {subtitleLines.length > 0 ? (
        <span
          className="w-full p2a-nsline font-medium p2a-sub"
          style={txtSh}
        >
          {renderTextLines(subtitleLines)}
        </span>
      ) : !isCardMode && !iconUrl ? (
        <span className="w-full truncate p2a-xs font-medium tracking-tight p2a-muted">
          {d.slug.replace(/^aws[_-]/i, "").replace(/[_-]/g, " ").slice(0, 14).toUpperCase()}
        </span>
      ) : null}
    </div>
  );

  return (
    <div
      ref={wrapRef}
      data-preview-status={d.previewStatus ?? undefined}
      onMouseEnter={() => {
        setHovered(true);
        const r = wrapRef.current?.getBoundingClientRect();
        setFlipTipLeft(Boolean(r && typeof window !== "undefined" && r.right + 286 > window.innerWidth));
      }}
      onMouseLeave={() => { setHovered(false); setFlipTipLeft(false); }}
      className={`group relative flex h-full w-full cursor-grab items-center justify-center overflow-visible bg-transparent p2a-tr active:cursor-grabbing ${
        isKilled
          ? "rounded-md opacity-65 ring-2 ring-red-500"
          : isDownstreamUnreachable
            ? "rounded-md opacity-45 grayscale-[40%]"
            : previewRing ||
              (d.bottleneck ? "rounded-sm p2a-del-ring" : selected ? "rounded-sm p2a-ring outline-amber-500" : "")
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

      {isKilled ? (
        <span
          data-testid={`node-killed-badge-${id}`}
          className="p2a-sh pointer-events-none absolute -top-2 -left-2 z-20 rounded bg-red-600 px-1 py-0.5 text-[8px] font-bold leading-none tracking-wider text-white"
        >
          KILLED
        </span>
      ) : isDownstreamUnreachable ? (
        <span
          data-testid={`node-unreachable-badge-${id}`}
          className="p2a-sh pointer-events-none absolute -top-2 -left-2 z-20 rounded bg-slate-700 px-1 py-0.5 text-[8px] font-bold leading-none tracking-wider text-slate-100"
        >
          NO TRAFFIC
        </span>
      ) : null}

      {showChaosBtn ? (
        <button
          type="button"
          data-testid={`chaos-kill-btn-${id}`}
          aria-label={isKilled ? `Revive ${d.label}` : `Kill ${d.label}`}
          onPointerDown={(e) => { e.stopPropagation(); }}
          onMouseDown={(e) => { e.stopPropagation(); }}
          onClick={(e) => {
            e.stopPropagation();
            playback?.onToggleKillNode?.(id);
          }}
          className={`p2a-sh nodrag nopan absolute -top-2 -right-2 z-30 rounded px-1.5 py-0.5 text-[9px] font-bold text-white transition ${
            isKilled ? "bg-emerald-600 hover:bg-emerald-500" : "bg-red-600 hover:bg-red-500"
          }`}
        >
          {isKilled ? "Revive" : "Kill"}
        </button>
      ) : null}

      {isMsDeployed && msBadge ? (
        <button
          type="button"
          data-testid={`ministack-dot-${id}`}
          title={`MiniStack ${msBadge.resourceName} (${msBadge.serviceKind ?? "local"}) — click to open console`}
          aria-label={`Open MiniStack console for ${d.label}`}
          onPointerDown={(e) => { e.stopPropagation(); }}
          onMouseDown={(e) => { e.stopPropagation(); }}
          onClick={(e) => {
            e.stopPropagation();
            onOpenMinistackConsole?.(id);
          }}
          className="p2a-sh nodrag nopan absolute -bottom-1.5 -right-1.5 z-20 h-3.5 w-3.5 rounded-full border border-slate-950 bg-emerald-400 hover:bg-emerald-300"
        />
      ) : null}

      {isCardMode ? (
        <div
          data-node-display-mode="card"
          className="p2a-card p2a-sh absolute top-1/2 left-1/2 flex min-h-[70px] w-[88px] -translate-x-1/2 -translate-y-1/2 flex-col items-center justify-center gap-1 overflow-hidden rounded-lg border px-1.5 py-1.5 text-center"
        >
          {iconBlock}
          <div data-testid={`node-label-${id}`} className="p2a-txt line-clamp-2 w-full text-[10px] leading-tight font-semibold">
            {labelLines.join(" ")}
          </div>
          {d.bottleneck || (isMsDeployed && msBadge) ? (
            <div className="flex shrink-0 items-center gap-1">
              {d.bottleneck ? <span className="rounded bg-red-600/90 px-1 text-[8px] font-bold text-white">HOT</span> : null}
              {isMsDeployed && msBadge ? <span className="rounded bg-emerald-600/90 px-1 text-[8px] font-bold text-white">MSTACK</span> : null}
            </div>
          ) : null}
        </div>
      ) : (
        iconBlock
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
            openQuickConnectPicker?.(id, dir, e.currentTarget.getBoundingClientRect());
          }}
          data-approached={isApproachedTarget ? "true" : undefined}
          className={`p2a-qc-handle ${
            showQuickControls ? "opacity-100 pointer-events-auto" : "opacity-0 pointer-events-none"
          } ${isApproachedTarget ? "p2a-qc-hit" : ""}`}
        >
          <IcoPlus className="pointer-events-none h-3 w-3" />
        </Handle>
      ))}

      {hovered && !pickerOpenHere && !isConnecting && !playback?.chaosMode ? (
        <div
          role="tooltip"
          data-testid="service-hover-tooltip"
          style={{ transform: "translateY(-50%)" }}
          className={`p2a-drawer p2a-sh pointer-events-none absolute top-1/2 z-50 w-64 rounded-lg border px-3 py-2 text-left ${
            flipTipLeft ? "right-[calc(100%+26px)]" : "left-[calc(100%+26px)]"
          }`}
        >
          <div className="text-sm font-bold leading-snug p2a-txt">{d.label}</div>
          <p className="mt-1 text-xs leading-relaxed p2a-sub">{d.description?.trim() || serviceDescription}</p>
        </div>
      ) : null}

      {isConnecting ? <ServiceApproachDetector id={id} onChange={setApproachedRaw} /> : null}

      {!isCardMode ? labelBlock : null}
    </div>
  );
};

export const AwsServiceNode = React.memo(AwsServiceNodeInner, memoPropsEqual);

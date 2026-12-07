import React from "react";

export interface CanvasPreviewPageOption {
  id: string;
  name: string;
}

export interface CanvasPreviewOverlay {
  active: boolean;
  title?: string;
  summary?: string;
  approveLabel?: string;
  busy?: boolean;
  previewPages?: CanvasPreviewPageOption[];
  activePreviewPageId?: string;
  onSelectPreviewPage?: (pageId: string) => void;
  onApprove?: () => void;
  onDiscard?: () => void;
  leftInset?: number;
  rightInset?: number;
}

export const CanvasPreviewBanner: React.FC<{ overlay: CanvasPreviewOverlay }> = ({ overlay }) => {
  const pages = overlay.previewPages ?? [];
  const activePageId = overlay.activePreviewPageId || pages[0]?.id;

  return (
    <div
      className="pointer-events-none absolute top-3 z-40 flex justify-center"
      style={{ left: overlay.leftInset ?? 16, right: overlay.rightInset ?? 16 }}
    >
      <div
        role="status"
        data-testid="canvas-preview-banner"
        className="p2a-drawer pointer-events-auto flex max-w-full flex-wrap items-center justify-center gap-2 rounded-full border border-emerald-500/60 px-3 py-1.5 text-xs shadow-xl backdrop-blur-md"
      >
      <span className="h-2 w-2 shrink-0 rounded-full bg-emerald-400" />
      <span className="whitespace-nowrap font-semibold">
        {overlay.title ?? "AI Preview Mode — Not committed yet"}
      </span>
      {overlay.summary ? (
        <span className="hidden max-w-[200px] truncate text-[11px] opacity-75 md:inline">
          {overlay.summary}
        </span>
      ) : null}
      {pages.length > 1 && overlay.onSelectPreviewPage ? (
        <div
          data-testid="canvas-preview-page-switcher"
          className="flex items-center gap-1 border-l border-[var(--p2a-border)] pl-2"
        >
          {pages.map((p, idx) => {
            const isActive = activePageId === p.id;
            return (
              <button
                key={p.id}
                type="button"
                data-testid={`canvas-preview-page-btn-${p.id}`}
                aria-pressed={isActive}
                onClick={() => overlay.onSelectPreviewPage?.(p.id)}
                className={`rounded-full px-2 py-0.5 text-[10px] font-semibold transition ${
                  isActive
                    ? "bg-[#FF9900] text-slate-950"
                    : "p2a-card border text-[var(--p2a-text-secondary)] hover:text-[var(--p2a-text)]"
                }`}
              >
                P{idx + 1}: {p.name}
              </button>
            );
          })}
        </div>
      ) : null}
      {overlay.onApprove ? (
        <button
          type="button"
          disabled={overlay.busy}
          onClick={overlay.onApprove}
          className="rounded-full bg-emerald-600 px-2.5 py-0.5 text-[11px] font-semibold text-white disabled:opacity-40"
        >
          {overlay.approveLabel ?? "Approve & Commit"}
        </button>
      ) : null}
      {overlay.onDiscard ? (
        <button
          type="button"
          disabled={overlay.busy}
          onClick={overlay.onDiscard}
          className="p2a-card rounded-full border px-2.5 py-0.5 text-[11px] font-medium disabled:opacity-40"
        >
          Discard
        </button>
      ) : null}
      </div>
    </div>
  );
};

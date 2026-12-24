import React, { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

import { IcoCheck, IcoChevron, IcoX } from "../SvgIcon";
import { TOUR_STEPS } from "./tourSteps";
import type { TourPlacement, TourRevealTarget } from "./tourSteps";

export interface TourGuideOverlayProps {
  open: boolean;
  onClose: () => void;
  onRevealChange?: (target: TourRevealTarget) => void;
}

interface TargetRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

interface CardPosition {
  left: number;
  top: number;
}

const DEFAULT_CARD_W = 356;
const DEFAULT_CARD_H = 228;
const EDGE_PAD = 12;
const CARD_GAP = 18;
const SPOTLIGHT_PAD = 6;
const MOTION_EASE = "220ms cubic-bezier(0.22, 1, 0.36, 1)";

function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max);
}

function rectsEqual(a: TargetRect | null, b: TargetRect | null): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return (
    Math.abs(a.left - b.left) < 0.5 &&
    Math.abs(a.top - b.top) < 0.5 &&
    Math.abs(a.width - b.width) < 0.5 &&
    Math.abs(a.height - b.height) < 0.5
  );
}

function measureSingle(selector: string): TargetRect | null {
  if (typeof document === "undefined") return null;
  const el = document.querySelector(selector);
  if (!el) return null;
  const r = el.getBoundingClientRect();
  if (r.width <= 0 || r.height <= 0) return null;
  return {
    left: r.left,
    top: r.top,
    right: r.right,
    bottom: r.bottom,
    width: r.width,
    height: r.height
  };
}

function measureTarget(selector: string, fallbackSelector?: string): TargetRect | null {
  return measureSingle(selector) ?? (fallbackSelector ? measureSingle(fallbackSelector) : null);
}

const PLACEMENT_FALLBACKS: Record<Exclude<TourPlacement, "center">, readonly Exclude<TourPlacement, "center">[]> = {
  right: ["right", "left", "bottom", "top"],
  left: ["left", "right", "bottom", "top"],
  bottom: ["bottom", "top", "right", "left"],
  top: ["top", "bottom", "right", "left"]
};

function resolvePlacement(
  rect: TargetRect,
  preferred: TourPlacement,
  vw: number,
  vh: number,
  cardW: number,
  cardH: number
): TourPlacement {
  if (preferred === "center") return "center";
  const fits: Record<Exclude<TourPlacement, "center">, boolean> = {
    right: rect.right + CARD_GAP + cardW <= vw - EDGE_PAD,
    left: rect.left - CARD_GAP - cardW >= EDGE_PAD,
    bottom: rect.bottom + CARD_GAP + cardH <= vh - EDGE_PAD,
    top: rect.top - CARD_GAP - cardH >= EDGE_PAD
  };
  for (const candidate of PLACEMENT_FALLBACKS[preferred]) {
    if (fits[candidate]) return candidate;
  }
  return preferred;
}

export function computeCardPosition(
  rect: TargetRect | null,
  placement: TourPlacement,
  vw: number,
  vh: number,
  cardW: number,
  cardH: number
): CardPosition {
  const effectiveW = Math.min(cardW, Math.max(0, vw - EDGE_PAD * 2));
  const effectiveH = Math.min(cardH, Math.max(0, vh - EDGE_PAD * 2));
  const maxLeft = Math.max(EDGE_PAD, vw - effectiveW - EDGE_PAD);
  const maxTop = Math.max(EDGE_PAD, vh - effectiveH - EDGE_PAD);

  if (!rect || placement === "center") {
    return {
      left: Math.round(clamp((vw - effectiveW) / 2, EDGE_PAD, maxLeft)),
      top: Math.round(clamp((vh - effectiveH) / 2, EDGE_PAD, maxTop))
    };
  }

  const side = resolvePlacement(rect, placement, vw, vh, effectiveW, effectiveH);
  let rawLeft = (vw - effectiveW) / 2;
  let rawTop = (vh - effectiveH) / 2;

  if (side === "right") {
    rawLeft = rect.right + CARD_GAP;
    rawTop = rect.top - 8;
  } else if (side === "left") {
    rawLeft = rect.left - CARD_GAP - effectiveW;
    rawTop = rect.top - 8;
  } else if (side === "bottom") {
    rawLeft = rect.left + rect.width / 2 - effectiveW / 2;
    rawTop = rect.bottom + CARD_GAP;
  } else if (side === "top") {
    rawLeft = rect.left + rect.width / 2 - effectiveW / 2;
    rawTop = rect.top - CARD_GAP - effectiveH;
  }

  return {
    left: Math.round(clamp(rawLeft, EDGE_PAD, maxLeft)),
    top: Math.round(clamp(rawTop, EDGE_PAD, maxTop))
  };
}

export const TourGuideOverlay: React.FC<TourGuideOverlayProps> = ({ open, onClose, onRevealChange }) => {
  const [stepIndex, setStepIndex] = useState(0);
  const [targetRect, setTargetRect] = useState<TargetRect | null>(null);
  const [viewport, setViewport] = useState(() => ({
    w: typeof window !== "undefined" ? window.innerWidth : 1280,
    h: typeof window !== "undefined" ? window.innerHeight : 800
  }));
  const [cardSize, setCardSize] = useState({ w: DEFAULT_CARD_W, h: DEFAULT_CARD_H });
  const prevOpenRef = useRef(false);
  const cardRef = useRef<HTMLDivElement | null>(null);

  const totalSteps = TOUR_STEPS.length;
  const safeIndex = clamp(stepIndex, 0, Math.max(0, totalSteps - 1));
  const step = TOUR_STEPS[safeIndex];
  const isFirst = safeIndex === 0;
  const isLast = safeIndex === totalSteps - 1;

  // Reset to step 0 whenever `open` transitions from false -> true (and clear on close)
  useLayoutEffect(() => {
    if (!open && prevOpenRef.current) {
      setStepIndex(0);
      setTargetRect(null);
    } else if (open && !prevOpenRef.current) {
      setStepIndex(0);
    }
    prevOpenRef.current = open;
  }, [open]);

  useEffect(() => {
    if (!open || !step) return undefined;
    onRevealChange?.(step.reveal ?? null);
    return () => {
      onRevealChange?.(null);
    };
  }, [open, step, onRevealChange]);

  const refreshGeometry = useCallback(() => {
    if (!open || !step) return;
    const nextW = window.innerWidth;
    const nextH = window.innerHeight;
    setViewport((prev) => (prev.w === nextW && prev.h === nextH ? prev : { w: nextW, h: nextH }));
    const measured = measureTarget(step.targetSelector, step.fallbackSelector);
    setTargetRect((prev) => (rectsEqual(prev, measured) ? prev : measured));
    const cardEl = cardRef.current;
    if (cardEl) {
      const cr = cardEl.getBoundingClientRect();
      if (cr.width > 0 && cr.height > 0) {
        setCardSize((prev) =>
          Math.abs(prev.w - cr.width) > 1 || Math.abs(prev.h - cr.height) > 1
            ? { w: cr.width, h: cr.height }
            : prev
        );
      }
    }
  }, [open, step]);

  // Measure target immediately on step/open change, via RAF, on resize/scroll, and when lazy menus mount
  useLayoutEffect(() => {
    if (!open) return undefined;
    refreshGeometry();
    const rafId = window.requestAnimationFrame(refreshGeometry);
    window.addEventListener("resize", refreshGeometry);
    window.addEventListener("scroll", refreshGeometry, true);
    const mo =
      typeof MutationObserver !== "undefined" && typeof document !== "undefined"
        ? new MutationObserver(refreshGeometry)
        : null;
    if (mo && document.body) {
      mo.observe(document.body, { childList: true, subtree: true });
    }
    return () => {
      window.cancelAnimationFrame(rafId);
      window.removeEventListener("resize", refreshGeometry);
      window.removeEventListener("scroll", refreshGeometry, true);
      mo?.disconnect();
    };
  }, [open, refreshGeometry]);

  // Focus dialog card when opened for keyboard accessibility
  useEffect(() => {
    if (!open) return;
    cardRef.current?.focus({ preventScroll: true });
  }, [open]);

  const handlePrev = useCallback(() => {
    setStepIndex((idx) => Math.max(0, idx - 1));
  }, []);

  const handleNext = useCallback(() => {
    if (safeIndex >= totalSteps - 1) {
      onClose();
      return;
    }
    setStepIndex((idx) => Math.min(totalSteps - 1, idx + 1));
  }, [safeIndex, totalSteps, onClose]);

  // Keyboard navigation while open: Escape closes, ArrowRight advances/finishes, ArrowLeft goes back
  useEffect(() => {
    if (!open) return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        e.stopPropagation();
        handleNext();
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        e.stopPropagation();
        handlePrev();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [open, onClose, handleNext, handlePrev]);

  if (!open || !step) return null;

  const StepIcon = step.icon;
  const cardPos = computeCardPosition(
    targetRect,
    step.placement,
    viewport.w,
    viewport.h,
    cardSize.w,
    cardSize.h
  );

  return (
    <div
      data-testid="tour-guide-overlay"
      onClick={onClose}
      className="fixed inset-0 z-[60] overflow-hidden"
      style={{
        backgroundColor: targetRect ? "transparent" : "rgba(2, 6, 23, 0.72)",
        transition: `background-color ${MOTION_EASE}`
      }}
    >
      {targetRect ? (
        <div
          data-testid="tour-spotlight-ring"
          aria-hidden="true"
          className="pointer-events-none fixed"
          style={{
            left: `${targetRect.left - SPOTLIGHT_PAD}px`,
            top: `${targetRect.top - SPOTLIGHT_PAD}px`,
            width: `${targetRect.width + SPOTLIGHT_PAD * 2}px`,
            height: `${targetRect.height + SPOTLIGHT_PAD * 2}px`,
            borderRadius: "14px",
            border: "2px solid rgba(148, 163, 184, 0.6)",
            boxShadow:
              "0 0 0 9999px rgba(2, 6, 23, 0.72), 0 0 24px rgba(99, 102, 241, 0.22)",
            transition: `left ${MOTION_EASE}, top ${MOTION_EASE}, width ${MOTION_EASE}, height ${MOTION_EASE}`
          }}
        />
      ) : null}

      <div
        ref={cardRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label="Interactive Tour Guide"
        aria-describedby="p2a-tour-step-desc"
        data-testid="tour-guide-card"
        data-tour-step-id={step.id}
        onClick={(e) => e.stopPropagation()}
        className="fixed w-[372px] max-w-[calc(100vw-24px)] max-h-[calc(100vh-24px)] overflow-y-auto rounded-2xl border p2a-drawer p2a-sh focus:outline-none"
        style={{
          left: `${cardPos.left}px`,
          top: `${cardPos.top}px`,
          transition: `left ${MOTION_EASE}, top ${MOTION_EASE}`
        }}
      >
        <div className="flex items-start gap-3 px-5 pt-4 pb-2.5">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border p2a-bdr p2a-bg-s">
            <StepIcon className={`h-5 w-5 ${step.iconCls}`} />
          </div>
          <div className="min-w-0 flex-1">
            <div
              data-testid="tour-step-counter"
              className="text-[11px] font-semibold tracking-wider uppercase p2a-muted"
            >
              {`STEP ${safeIndex + 1} OF ${totalSteps}`}
            </div>
            <h2 className="mt-0.5 text-[16px] font-bold leading-snug p2a-txt">
              {step.title}
            </h2>
          </div>
          <button
            type="button"
            aria-label="Close tour guide"
            data-testid="tour-close-btn"
            onClick={onClose}
            className="p2a-close -mr-1 -mt-1 shrink-0"
          >
            <IcoX className="h-4 w-4" />
          </button>
        </div>

        <p
          id="p2a-tour-step-desc"
          className={`px-5 ${step.highlights && step.highlights.length > 0 ? "pb-2.5" : "pb-4"} text-[13px] leading-relaxed p2a-sub`}
        >
          {step.description}
        </p>

        {step.highlights && step.highlights.length > 0 ? (
          <ul
            data-testid="tour-step-highlights"
            className="px-5 pb-3.5 space-y-1 text-[12px] leading-relaxed p2a-sub"
          >
            {step.highlights.map((item, idx) => (
              <li key={idx} className="flex items-start gap-1.5">
                <span
                  aria-hidden="true"
                  style={{ backgroundColor: "var(--p2a-text)" }}
                  className="mt-1.5 h-1 w-1 shrink-0 rounded-full opacity-45"
                />
                <span>{item}</span>
              </li>
            ))}
          </ul>
        ) : null}

        <div className="flex items-center justify-between gap-3 border-t p2a-bdr px-5 py-3">
          <div
            className="flex items-center gap-1.5"
            role="group"
            aria-label="Tour progress"
          >
            {TOUR_STEPS.map((s, idx) => {
              const active = idx === safeIndex;
              return (
                <button
                  key={s.id}
                  type="button"
                  data-testid={`tour-dot-${idx}`}
                  aria-label={`Go to step ${idx + 1}: ${s.title}`}
                  aria-current={active ? "step" : undefined}
                  onClick={() => setStepIndex(idx)}
                  style={{ backgroundColor: "var(--p2a-text)" }}
                  className={
                    active
                      ? "h-1.5 w-5 rounded-full transition-all duration-200"
                      : "h-1.5 w-1.5 rounded-full opacity-35 transition-all duration-200 hover:opacity-70"
                  }
                />
              );
            })}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              data-testid="tour-prev-btn"
              aria-label="Previous step"
              disabled={isFirst}
              onClick={handlePrev}
              className="flex h-8 w-8 items-center justify-center rounded-lg border p2a-bdr p2a-card p2a-hov transition-colors disabled:opacity-35"
            >
              <IcoChevron className="h-3.5 w-3.5 rotate-90" />
            </button>
            <button
              type="button"
              data-testid="tour-next-btn"
              onClick={handleNext}
              style={{
                backgroundColor: "var(--p2a-text)",
                color: "var(--p2a-surface)"
              }}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg px-3.5 text-xs font-semibold transition-opacity hover:opacity-90"
            >
              <span>{isLast ? "Finish" : "Next"}</span>
              {isLast ? (
                <IcoCheck className="h-3.5 w-3.5" />
              ) : (
                <IcoChevron className="h-3.5 w-3.5 -rotate-90" />
              )}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};

export default TourGuideOverlay;

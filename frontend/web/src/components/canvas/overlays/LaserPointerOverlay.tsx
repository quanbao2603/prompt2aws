import React, { useCallback, useEffect, useRef } from "react";

export interface LaserPoint {
  x: number;
  y: number;
  t: number;
}

export interface LaserStroke {
  id: number;
  points: LaserPoint[];
}

export const LASER_TRAIL_TTL_MS = 950;
const MAX_STROKES = 16;

export function appendLaserPoint(
  strokes: LaserStroke[],
  strokeId: number,
  point: LaserPoint,
  maxPoints = 600,
  minDistSq = 2.25
): LaserStroke[] {
  const existing = strokes.find((stroke) => stroke.id === strokeId);
  if (!existing) {
    return [...strokes.slice(-(MAX_STROKES - 1)), { id: strokeId, points: [point] }];
  }
  const last = existing.points[existing.points.length - 1];
  if (last && (point.x - last.x) ** 2 + (point.y - last.y) ** 2 < minDistSq) return strokes;
  return strokes.map((stroke) =>
    stroke.id === strokeId ? { ...stroke, points: [...stroke.points, point].slice(-maxPoints) } : stroke
  );
}

export function pruneLaserStrokes(
  strokes: LaserStroke[],
  now: number,
  ttlMs = LASER_TRAIL_TTL_MS
): LaserStroke[] {
  return strokes
    .map((stroke) => ({ ...stroke, points: stroke.points.filter((point) => now - point.t <= ttlMs) }))
    .filter((stroke) => stroke.points.length > 0);
}

function drawLaserFrame(
  context: CanvasRenderingContext2D,
  width: number,
  height: number,
  strokes: LaserStroke[],
  cursor: LaserPoint | null,
  now: number
) {
  context.clearRect(0, 0, width, height);
  context.lineCap = "round";
  context.lineJoin = "round";
  for (const stroke of strokes) {
    const points = stroke.points;
    if (points.length < 2) continue;
    const lastIndex = points.length - 1;
    for (let index = 1; index < points.length; index += 1) {
      const prev = points[index - 1];
      const curr = points[index];
      const next = points[index + 1];
      if (!prev || !curr) continue;
      const startX = index === 1 ? prev.x : (prev.x + curr.x) / 2;
      const startY = index === 1 ? prev.y : (prev.y + curr.y) / 2;
      const endX = next ? (curr.x + next.x) / 2 : curr.x;
      const endY = next ? (curr.y + next.y) / 2 : curr.y;
      const life = Math.max(0, 1 - (now - curr.t) / LASER_TRAIL_TTL_MS);
      const alpha = Math.pow(life, 1.35);
      if (alpha <= 0) continue;
      const taper = 0.22 + 0.78 * (index / lastIndex);
      context.beginPath();
      context.moveTo(startX, startY);
      context.quadraticCurveTo(curr.x, curr.y, endX, endY);

      // Zero-shadowBlur multi-pass neon rendering keeps 60-144 FPS under rapid sweeps.
      context.strokeStyle = `rgba(255, 42, 42, ${alpha * 0.14})`;
      context.lineWidth = 6.5 * taper;
      context.stroke();

      context.strokeStyle = `rgba(255, 56, 56, ${alpha * 0.36})`;
      context.lineWidth = 3.2 * taper;
      context.stroke();

      context.strokeStyle = `rgba(255, 130, 130, ${alpha * 0.94})`;
      context.lineWidth = 1.4 * taper;
      context.stroke();
    }
  }
  if (!cursor) return;
  const glow = context.createRadialGradient(cursor.x, cursor.y, 0, cursor.x, cursor.y, 16);
  glow.addColorStop(0, "rgba(255, 62, 62, 0.45)");
  glow.addColorStop(0.45, "rgba(255, 45, 45, 0.18)");
  glow.addColorStop(1, "rgba(255, 45, 45, 0)");
  context.beginPath();
  context.arc(cursor.x, cursor.y, 16, 0, Math.PI * 2);
  context.fillStyle = glow;
  context.fill();
  context.beginPath();
  context.arc(cursor.x, cursor.y, 9.5, 0, Math.PI * 2);
  context.strokeStyle = "rgba(255, 115, 115, 0.28)";
  context.lineWidth = 1;
  context.stroke();
  context.beginPath();
  context.arc(cursor.x, cursor.y, 5, 0, Math.PI * 2);
  context.fillStyle = "rgba(255, 70, 70, 0.32)";
  context.fill();
  context.beginPath();
  context.arc(cursor.x, cursor.y, 4.2, 0, Math.PI * 2);
  context.fillStyle = "#ff4545";
  context.fill();
  context.beginPath();
  context.arc(cursor.x, cursor.y, 1.4, 0, Math.PI * 2);
  context.fillStyle = "rgba(255, 210, 210, 0.45)";
  context.fill();
}

export interface LaserPointerOverlayProps {
  active: boolean;
  onExit?: () => void;
}

export const LaserPointerOverlay: React.FC<LaserPointerOverlayProps> = ({ active, onExit }) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const strokesRef = useRef<LaserStroke[]>([]);
  const cursorRef = useRef<LaserPoint | null>(null);
  const activeStrokeIdRef = useRef<number | null>(null);
  const lastPointRef = useRef<LaserPoint | null>(null);
  const nextStrokeIdRef = useRef(0);
  const rafRef = useRef<number | null>(null);

  const draw = useCallback(() => {
    const canvas = canvasRef.current;
    const context = canvas?.getContext("2d");
    if (!canvas || !context) return;
    const ratio = window.devicePixelRatio || 1;
    const bounds = canvas.getBoundingClientRect();
    const width = bounds.width;
    const height = bounds.height;
    if (width <= 0 || height <= 0) return;
    const pixelWidth = Math.round(width * ratio);
    const pixelHeight = Math.round(height * ratio);
    if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) {
      canvas.width = pixelWidth;
      canvas.height = pixelHeight;
    }
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    const now = performance.now();
    strokesRef.current = pruneLaserStrokes(strokesRef.current, now);
    drawLaserFrame(context, width, height, strokesRef.current, cursorRef.current, now);
  }, []);

  const stopAnimation = useCallback(() => {
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
    rafRef.current = null;
  }, []);

  const startAnimation = useCallback(() => {
    if (rafRef.current !== null) return;
    const tick = () => {
      rafRef.current = null;
      draw();
      if (strokesRef.current.length > 0) {
        rafRef.current = requestAnimationFrame(tick);
      }
    };
    rafRef.current = requestAnimationFrame(tick);
  }, [draw]);

  useEffect(() => {
    if (!active) {
      stopAnimation();
      strokesRef.current = [];
      cursorRef.current = null;
      activeStrokeIdRef.current = null;
      lastPointRef.current = null;
      return;
    }
    const canvas = canvasRef.current;
    if (!canvas) return;
    draw();
    const resize = () => draw();
    window.addEventListener("resize", resize);
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(resize) : null;
    observer?.observe(canvas);
    return () => {
      window.removeEventListener("resize", resize);
      observer?.disconnect();
      stopAnimation();
    };
  }, [active, draw, stopAnimation]);

  if (!active) return null;

  const recordPointerPoint = (point: LaserPoint) => {
    const last = lastPointRef.current;
    const needsNewStroke =
      activeStrokeIdRef.current === null ||
      !last ||
      point.t - last.t > LASER_TRAIL_TTL_MS;
    if (needsNewStroke) {
      activeStrokeIdRef.current = ++nextStrokeIdRef.current;
    }
    cursorRef.current = point;
    lastPointRef.current = point;
    const strokeId = activeStrokeIdRef.current;
    if (strokeId !== null) {
      strokesRef.current = appendLaserPoint(strokesRef.current, strokeId, point);
    }
    startAnimation();
  };

  const clearHoverPoint = () => {
    cursorRef.current = null;
    activeStrokeIdRef.current = null;
    lastPointRef.current = null;
    if (strokesRef.current.length === 0) draw();
  };

  const recordMoveSamples = (event: React.PointerEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    const fallbackPoint = (): LaserPoint => ({
      x: event.clientX - rect.left,
      y: event.clientY - rect.top,
      t: performance.now()
    });
    const raws = event.nativeEvent.getCoalescedEvents?.();
    if (!raws || raws.length === 0) {
      recordPointerPoint(fallbackPoint());
      return;
    }
    const baseNow = performance.now();
    const lastRaw = raws[raws.length - 1];
    const lastTs = lastRaw ? lastRaw.timeStamp : 0;
    for (const raw of raws) {
      if (typeof raw.clientX !== "number" || typeof raw.clientY !== "number") continue;
      const delta = lastTs > 0 && raw.timeStamp > 0 ? Math.max(0, lastTs - raw.timeStamp) : 0;
      recordPointerPoint({
        x: raw.clientX - rect.left,
        y: raw.clientY - rect.top,
        t: baseNow - delta
      });
    }
    if (!raws.some((raw) => typeof raw.clientX === "number" && typeof raw.clientY === "number")) {
      recordPointerPoint(fallbackPoint());
    }
  };

  return (
    <div
      data-testid="laser-pointer-overlay"
      className="pointer-events-auto absolute inset-0 z-[25] cursor-none select-none touch-none"
      onPointerDown={(event) => {
        if (event.button === 0) event.preventDefault();
        recordMoveSamples(event);
      }}
      onPointerMove={recordMoveSamples}
      onPointerUp={() => {}}
      onPointerCancel={() => {
        clearHoverPoint();
      }}
      onPointerLeave={() => {
        clearHoverPoint();
      }}
    >
      <canvas ref={canvasRef} data-testid="laser-pointer-canvas" className="block h-full w-full" aria-hidden="true" />
      <div className="p2a-drawer p2a-sh pointer-events-none absolute bottom-2 left-1/2 flex -translate-x-1/2 items-center gap-2 rounded-full border px-3 py-1.5 text-xs">
        <span className="h-2 w-2 rounded-full bg-red-500 shadow-[0_0_8px_rgba(255,69,69,0.9)]" aria-hidden="true" />
        <span className="font-medium">Laser Pointer</span>
        <span className="p2a-muted text-[10px]">Esc</span>
        <button
          type="button"
          data-testid="laser-exit-btn"
          aria-label="Exit laser pointer"
          className="p2a-close pointer-events-auto ml-1 cursor-pointer rounded-full"
          onPointerDown={(event) => event.stopPropagation()}
          onPointerMove={(event) => event.stopPropagation()}
          onClick={onExit}
        >
          ×
        </button>
      </div>
    </div>
  );
};

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  appendLaserPoint,
  LASER_TRAIL_TTL_MS,
  LaserPointerOverlay,
  pruneLaserStrokes
} from "./LaserPointerOverlay";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("LaserPointerOverlay helpers", () => {
  it("dedupes close points, caps points per stroke, and supports multiple strokes", () => {
    const s1 = appendLaserPoint([], 1, { x: 10, y: 10, t: 0 });
    const s2 = appendLaserPoint(s1, 1, { x: 11, y: 11, t: 5 });
    expect(s2).toBe(s1);

    let next = s2;
    for (let i = 1; i <= 6; i += 1) {
      next = appendLaserPoint(next, 1, { x: 10 + i * 5, y: 10, t: i * 10 }, 3);
    }
    expect(next.length).toBe(1);
    expect(next[0]?.points.length).toBe(3);

    const multi = appendLaserPoint(next, 2, { x: 50, y: 50, t: 80 });
    expect(multi.length).toBe(2);
    expect(multi[1]?.id).toBe(2);
  });

  it("prunes expired points and drops empty strokes", () => {
    const strokes = [
      { id: 1, points: [{ x: 0, y: 0, t: 0 }, { x: 1, y: 1, t: 800 }] },
      { id: 2, points: [{ x: 2, y: 2, t: 100 }] }
    ];
    const pruned = pruneLaserStrokes(strokes, LASER_TRAIL_TTL_MS + 200);
    expect(pruned).toEqual([{ id: 1, points: [{ x: 1, y: 1, t: 800 }] }]);
  });
});

function mockCanvas2D() {
  const drawCalls = { beginPath: 0, stroke: 0, arc: 0, fill: 0, clearRect: 0, gradients: 0, quadratic: 0, shadowBlurUsed: 0 };
  const mockContext: Partial<CanvasRenderingContext2D> = {
    clearRect: () => { drawCalls.clearRect += 1; },
    beginPath: () => { drawCalls.beginPath += 1; },
    moveTo: () => {},
    quadraticCurveTo: () => { drawCalls.quadratic += 1; },
    stroke: () => { drawCalls.stroke += 1; },
    fill: () => { drawCalls.fill += 1; },
    arc: () => { drawCalls.arc += 1; },
    setTransform: () => {},
    createRadialGradient: () => {
      drawCalls.gradients += 1;
      return { addColorStop: () => {} } as unknown as CanvasGradient;
    }
  };
  let shadowBlurValue = 0;
  Object.defineProperty(mockContext, "shadowBlur", {
    get: () => shadowBlurValue,
    set: (v: number) => {
      shadowBlurValue = v;
      if (v > 0) drawCalls.shadowBlurUsed += 1;
    }
  });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(mockContext as CanvasRenderingContext2D);
  vi.spyOn(HTMLCanvasElement.prototype, "getBoundingClientRect").mockReturnValue({
    x: 0, y: 0, left: 0, top: 0, right: 500, bottom: 400, width: 500, height: 400, toJSON: () => ({})
  } as DOMRect);
  const pending: FrameRequestCallback[] = [];
  const rafSpy = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
    pending.push(cb);
    return pending.length;
  });
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});
  return { drawCalls, pending, rafSpy };
}

describe("LaserPointerOverlay component", () => {
  it("renders nothing when inactive", () => {
    render(<LaserPointerOverlay active={false} />);
    expect(screen.queryByTestId("laser-pointer-overlay")).toBeNull();
  });

  it("draws smooth glowing trails immediately on pointer move without holding mouse button and exits via button", () => {
    const { drawCalls, pending, rafSpy } = mockCanvas2D();
    const onExit = vi.fn();
    render(<LaserPointerOverlay active={true} onExit={onExit} />);
    const overlay = screen.getByTestId("laser-pointer-overlay");
    expect(screen.getByTestId("laser-pointer-canvas")).toBeTruthy();
    const exitBtn = screen.getByTestId("laser-exit-btn");

    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 40, clientY: 40 });
    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 120, clientY: 90 });
    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 200, clientY: 140 });
    fireEvent.pointerLeave(overlay);
    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 280, clientY: 180 });
    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 340, clientY: 210 });

    const frame = pending.shift();
    frame?.(10_000);

    expect(drawCalls.clearRect).toBeGreaterThan(0);
    expect(drawCalls.arc).toBeGreaterThan(0);
    expect(drawCalls.gradients).toBeGreaterThan(0);
    expect(drawCalls.quadratic).toBeGreaterThan(0);
    expect(drawCalls.stroke).toBeGreaterThanOrEqual(6);
    expect(drawCalls.shadowBlurUsed).toBe(0);
    expect(rafSpy).toHaveBeenCalled();

    fireEvent.click(exitBtn);
    expect(onExit).toHaveBeenCalledTimes(1);
  });

  it("keeps rapid back-and-forth sweeps (>400px per move) continuous without breaking the trail", () => {
    const { drawCalls, pending } = mockCanvas2D();
    render(<LaserPointerOverlay active={true} />);
    const overlay = screen.getByTestId("laser-pointer-overlay");

    // 4 points = 3 segments, each hops >400px across the canvas in a single move.
    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 40, clientY: 100 });
    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 480, clientY: 120 });
    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 50, clientY: 220 });
    fireEvent.pointerMove(overlay, { pointerId: 1, clientX: 470, clientY: 260 });

    const frame = pending.shift();
    frame?.(10_000);

    // 3 continuous Bezier segments -> 3 quadraticCurveTo calls and 9 strokes (3 glow passes each).
    expect(drawCalls.quadratic).toBe(3);
    expect(drawCalls.stroke).toBeGreaterThanOrEqual(9);
  });

  it("ingests coalesced hardware pointer samples for high-frequency sweeps", () => {
    const { drawCalls, pending } = mockCanvas2D();
    render(<LaserPointerOverlay active={true} />);
    const overlay = screen.getByTestId("laser-pointer-overlay");

    const coalesced = [
      { clientX: 100, clientY: 100, timeStamp: 1000 },
      { clientX: 160, clientY: 105, timeStamp: 1004 },
      { clientX: 220, clientY: 110, timeStamp: 1008 },
      { clientX: 280, clientY: 115, timeStamp: 1012 }
    ];
    const moveEv = new Event("pointermove", { bubbles: true });
    Object.defineProperties(moveEv, {
      clientX: { value: 280 },
      clientY: { value: 115 },
      pointerId: { value: 1 },
      getCoalescedEvents: { value: () => coalesced }
    });
    overlay.dispatchEvent(moveEv);

    const frame = pending.shift();
    frame?.(10_000);

    // 4 coalesced points -> 3 Bezier segments -> at least 9 stroke calls.
    expect(drawCalls.quadratic).toBe(3);
    expect(drawCalls.stroke).toBeGreaterThanOrEqual(9);
  });
});

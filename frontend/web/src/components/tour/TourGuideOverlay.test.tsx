import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import TourGuideOverlayDefault, {
  computeCardPosition,
  TourGuideOverlay
} from "./TourGuideOverlay";
import { TOUR_STEPS } from "./tourSteps";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function mountTarget(testId: string, rect: Partial<DOMRect>): HTMLElement {
  const el = document.createElement("button");
  el.setAttribute("data-testid", testId);
  const fullRect: DOMRect = {
    x: rect.left ?? 0,
    y: rect.top ?? 0,
    left: rect.left ?? 0,
    top: rect.top ?? 0,
    width: rect.width ?? 40,
    height: rect.height ?? 40,
    right: (rect.left ?? 0) + (rect.width ?? 40),
    bottom: (rect.top ?? 0) + (rect.height ?? 40),
    toJSON: () => ({})
  };
  vi.spyOn(el, "getBoundingClientRect").mockReturnValue(fullRect);
  document.body.appendChild(el);
  return el;
}

describe("TOUR_STEPS catalog", () => {
  it("defines 10 truthful prompt2aws steps with unique IDs, selectors, and valid metadata", () => {
    expect(TOUR_STEPS).toHaveLength(10);
    expect(TourGuideOverlayDefault).toBe(TourGuideOverlay);

    const ids = new Set(TOUR_STEPS.map((s) => s.id));
    const selectors = new Set(TOUR_STEPS.map((s) => s.targetSelector));
    expect(ids.size).toBe(10);
    expect(selectors.size).toBe(10);

    for (const step of TOUR_STEPS) {
      expect(step.title.trim().length).toBeGreaterThan(0);
      expect(step.description.trim().length).toBeGreaterThan(20);
      expect(step.targetSelector).toMatch(/^\[data-testid="[a-z0-9-]+"\]$/);
      expect(typeof step.icon).toBe("function");
      expect(step.iconCls).toMatch(/^p2a-/);
    }

    const byId = new Map(TOUR_STEPS.map((s) => [s.id, s]));
    expect(byId.get("ai-architect")?.description).toMatch(/OpenAI.*Gemini.*Bedrock.*Ollama.*BYOK/i);
    expect(byId.get("workbench-tools")?.description).toMatch(/Well-Architected.*Terraform.*CloudFormation/i);
    expect(byId.get("import-export")?.description).toMatch(/Draw\.io.*Terraform.*SVG.*PNG/i);
  });
});

describe("TourGuideOverlay", () => {
  it("returns null when closed and resets to step 1 whenever reopened", () => {
    const onClose = vi.fn();
    const { rerender } = render(<TourGuideOverlay open={false} onClose={onClose} />);
    expect(screen.queryByTestId("tour-guide-card")).toBeNull();

    rerender(<TourGuideOverlay open onClose={onClose} />);
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 1 OF 10");

    fireEvent.click(screen.getByTestId("tour-next-btn"));
    fireEvent.click(screen.getByTestId("tour-next-btn"));
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 3 OF 10");

    rerender(<TourGuideOverlay open={false} onClose={onClose} />);
    expect(screen.queryByTestId("tour-guide-card")).toBeNull();

    rerender(<TourGuideOverlay open onClose={onClose} />);
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 1 OF 10");
  });

  it("steps through all 10 steps with Next/Prev buttons and calls onClose on Finish", () => {
    const onClose = vi.fn();
    render(<TourGuideOverlay open onClose={onClose} />);

    const prevBtn = screen.getByTestId("tour-prev-btn") as HTMLButtonElement;
    const nextBtn = screen.getByTestId("tour-next-btn") as HTMLButtonElement;

    expect(prevBtn.disabled).toBe(true);
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 1 OF 10");
    expect(nextBtn.textContent).toContain("Next");

    for (let i = 1; i < TOUR_STEPS.length; i += 1) {
      fireEvent.click(nextBtn);
      expect(screen.getByTestId("tour-step-counter").textContent).toBe(`STEP ${i + 1} OF 10`);
      expect(screen.getByTestId("tour-guide-card").textContent).toContain(TOUR_STEPS[i].title);
      expect(prevBtn.disabled).toBe(false);
    }

    // Last step shows Finish
    expect(nextBtn.textContent).toContain("Finish");
    expect(onClose).not.toHaveBeenCalled();

    // Go back one step then forward again
    fireEvent.click(prevBtn);
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 9 OF 10");
    expect(nextBtn.textContent).toContain("Next");

    fireEvent.click(nextBtn);
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 10 OF 10");
    expect(nextBtn.textContent).toContain("Finish");

    // Clicking Finish invokes onClose
    fireEvent.click(nextBtn);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("jumps directly to any step when clicking progress dots", () => {
    const onClose = vi.fn();
    render(<TourGuideOverlay open onClose={onClose} />);

    const dot6 = screen.getByTestId("tour-dot-6");
    fireEvent.click(dot6);
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 7 OF 10");
    expect(dot6.getAttribute("aria-current")).toBe("step");
    expect(screen.getByTestId("tour-guide-card").textContent).toContain(TOUR_STEPS[6].title);

    const dot0 = screen.getByTestId("tour-dot-0");
    fireEvent.click(dot0);
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 1 OF 10");
    expect(dot0.getAttribute("aria-current")).toBe("step");
  });

  it("supports ArrowRight, ArrowLeft, and Escape keyboard shortcuts", () => {
    const onClose = vi.fn();
    render(<TourGuideOverlay open onClose={onClose} />);

    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 1 OF 10");

    // ArrowLeft on first step stays at step 1
    fireEvent.keyDown(window, { key: "ArrowLeft" });
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 1 OF 10");

    // ArrowRight advances
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 2 OF 10");

    // ArrowLeft returns to step 1
    fireEvent.keyDown(window, { key: "ArrowLeft" });
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 1 OF 10");

    // Jump to last step and press ArrowRight -> closes tour
    fireEvent.click(screen.getByTestId("tour-dot-9"));
    expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 10 OF 10");
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(onClose).toHaveBeenCalledTimes(1);

    // Escape closes tour
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("closes via close button and outside backdrop clicks, but not inside-card clicks", () => {
    const onClose = vi.fn();
    render(<TourGuideOverlay open onClose={onClose} />);

    fireEvent.click(screen.getByTestId("tour-guide-card"));
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("tour-close-btn"));
    expect(onClose).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("tour-guide-overlay"));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("positions spotlight cutout ring around present DOM target and gracefully centers when missing or zero-sized", () => {
    const onClose = vi.fn();
    const targetEl = mountTarget("dock-ai", { left: 16, top: 120, width: 36, height: 36 });
    const zeroEl = mountTarget("dock-panel", { left: 16, top: 170, width: 0, height: 0 });

    try {
      render(<TourGuideOverlay open onClose={onClose} />);

      // Step 1 target exists with non-zero box -> spotlight ring rendered with 6px padding
      const ring = screen.getByTestId("tour-spotlight-ring");
      expect(ring.style.left).toBe("10px");
      expect(ring.style.top).toBe("114px");
      expect(ring.style.width).toBe("48px");
      expect(ring.style.height).toBe("48px");

      // Step 2 target has zero dimensions -> gracefully hides cutout ring & centers card
      fireEvent.click(screen.getByTestId("tour-next-btn"));
      expect(screen.queryByTestId("tour-spotlight-ring")).toBeNull();
      expect(screen.getByTestId("tour-guide-card")).toBeTruthy();

      // Step 3 target is absent from DOM -> renders gracefully without throwing
      fireEvent.click(screen.getByTestId("tour-next-btn"));
      expect(screen.queryByTestId("tour-spotlight-ring")).toBeNull();
      expect(screen.getByTestId("tour-step-counter").textContent).toBe("STEP 3 OF 10");
    } finally {
      targetEl.remove();
      zeroEl.remove();
    }
  });

  it("re-measures spotlight ring geometry on window resize", () => {
    const onClose = vi.fn();
    const targetEl = mountTarget("dock-ai", { left: 20, top: 100, width: 36, height: 36 });

    try {
      render(<TourGuideOverlay open onClose={onClose} />);
      const ring = screen.getByTestId("tour-spotlight-ring");
      expect(ring.style.left).toBe("14px");
      expect(ring.style.top).toBe("94px");

      vi.spyOn(targetEl, "getBoundingClientRect").mockReturnValue({
        x: 48,
        y: 160,
        left: 48,
        top: 160,
        width: 44,
        height: 44,
        right: 92,
        bottom: 204,
        toJSON: () => ({})
      });
      fireEvent(window, new Event("resize"));
      expect(screen.getByTestId("tour-spotlight-ring").style.left).toBe("42px");
      expect(screen.getByTestId("tour-spotlight-ring").style.top).toBe("154px");
      expect(screen.getByTestId("tour-spotlight-ring").style.width).toBe("56px");
    } finally {
      targetEl.remove();
    }
  });
});

describe("computeCardPosition", () => {
  it("places right/bottom cleanly, flips when space is tight, and clamps inside viewport", () => {
    // Standard right placement
    const rightPos = computeCardPosition(
      { left: 16, top: 120, right: 52, bottom: 156, width: 36, height: 36 },
      "right",
      1280,
      800,
      356,
      228
    );
    expect(rightPos).toEqual({ left: 70, top: 112 });

    // Flips from right to left when target is near right edge
    const flippedLeft = computeCardPosition(
      { left: 1200, top: 120, right: 1240, bottom: 156, width: 40, height: 36 },
      "right",
      1280,
      800,
      356,
      228
    );
    expect(flippedLeft).toEqual({ left: 826, top: 112 });

    // Bottom placement clamped inside right viewport edge
    const bottomClamped = computeCardPosition(
      { left: 1100, top: 8, right: 1250, bottom: 44, width: 150, height: 36 },
      "bottom",
      1280,
      800,
      356,
      228
    );
    expect(bottomClamped).toEqual({ left: 912, top: 62 });

    // Null rect centers smoothly
    const centered = computeCardPosition(null, "right", 1024, 768, 356, 228);
    expect(centered).toEqual({ left: 334, top: 270 });
  });
});
